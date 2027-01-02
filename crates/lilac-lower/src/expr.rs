//! Expressions: places and the values they read.

use lilac_hir::{HirCallee, HirExpr, HirExprKind, HirFormat, HirFunc, Layout};
use lilac_ir::{
    ArithOp, LirConst, LirData, LirFormat, LirInst, LirOperand, LirTerm, LirTy, PlaceName, Reg,
    Symbol,
};
use lilac_span::Span;
use lilac_ty::{Builtin, TypeRef};

use crate::{is_fresh, FnState, Lower, Place};

impl Lower<'_> {
    pub(crate) fn place_of(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
    ) -> Place {
        match &expr.kind {
            HirExprKind::Local(id) => match state.places.get(id) {
                Some(place) => Place::Direct(place.clone()),
                None => lilac_error::bug!(expr.span, "use of an undeclared local"),
            },
            HirExprKind::Deref(inner) => {
                if let HirExprKind::Local(id) = inner.kind {
                    if let Some(place) = state.places.get(&id) {
                        return Place::Indirect(place.clone());
                    }
                }
                let pointer = self.value(state, func, inner);
                Place::Indirect(self.fresh_place(state, pointer, inner.ty, expr.span))
            }
            HirExprKind::Global(def) => self.global_place(state, *def, expr.ty, expr.span),
            HirExprKind::Field { base, index } => {
                let base_place = if base.is_place() {
                    self.place_of(state, func, base)
                } else {
                    let operand = self.value(state, func, base);
                    Place::Direct(self.spill(state, operand, base.ty, base.span))
                };
                let (name, _) = self.field_name(base.ty.id, *index);
                self.field_place(state, &base_place, *index, &name, expr.ty, expr.span)
            }
            _ => {
                let operand = self.value(state, func, expr);
                Place::Direct(self.spill(state, operand, expr.ty, expr.span))
            }
        }
    }

    /// The place of field `index` of the aggregate at `base`.
    pub(crate) fn field_place(
        &mut self,
        state: &mut FnState,
        base: &Place,
        index: u32,
        name: &str,
        ty: TypeRef,
        span: Span,
    ) -> Place {
        // A field that is itself a reference has a pointer-to-pointer address,
        // which LIR spells as the opaque `ref #unknown`.
        let pointer_ty = if ty.is_ref {
            LirTy::opaque_ref()
        } else {
            self.lir_ty(ty).to_ref()
        };
        let reg = state.reg();
        state.emit(LirInst::FieldAddr {
            obj: base.name().to_owned(),
            name: name.to_owned(),
            idx: index,
            dst: reg.clone(),
            ty: pointer_ty.clone(),
            span,
        });
        let holder = state.tmp_lir(pointer_ty, span);
        state.emit(LirInst::CopyPlace {
            src: LirOperand::Reg(reg),
            dst: holder.clone(),
            span,
        });
        Place::Indirect(holder)
    }

    /// A fresh `ref T` place holding the address of `place`.
    pub(crate) fn ref_place(
        &mut self,
        state: &mut FnState,
        place: &Place,
        ty: TypeRef,
        span: Span,
    ) -> PlaceName {
        let pointer = self.lir_ty(ty).to_ref();
        let reg = state.reg();
        match place {
            Place::Direct(name) => state.emit(LirInst::Addr {
                place: name.clone(),
                dst: reg.clone(),
                ty: pointer.clone(),
                span,
            }),
            Place::Indirect(name) => state.emit(LirInst::CopyReg {
                src: LirOperand::Place(name.clone()),
                dst: reg.clone(),
                ty: pointer.clone(),
                span,
            }),
        }
        let holder = state.tmp_lir(pointer, span);
        state.emit(LirInst::CopyPlace {
            src: LirOperand::Reg(reg),
            dst: holder.clone(),
            span,
        });
        holder
    }

    /// Evaluates an expression into a value that moves into a new owner:
    /// places are copied (hooks applied), fresh values are taken.
    pub(crate) fn read(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
    ) -> LirOperand {
        if expr.is_place() && self.needs_copy(expr.ty) {
            let place = self.place_of(state, func, expr);
            return self.copy_out(state, &place, expr.ty, expr.span);
        }
        if let HirExprKind::Move(inner) = &expr.kind {
            // The new owner takes the bits straight from the place.
            let place = self.place_of(state, func, inner);
            let lir = self.lir_ty(expr.ty);
            let value = state.read_place(&place, &lir, expr.span);
            Self::mark_expr(state, func, inner, false);
            return value;
        }
        let operand = self.value(state, func, expr);
        if let LirOperand::Place(place) = &operand {
            if is_fresh(place) {
                Self::take_temp(state, place);
            }
        }
        operand
    }

    /// `read` into a fresh place (call arguments).
    pub(crate) fn arg(&mut self, state: &mut FnState, func: &HirFunc, expr: &HirExpr) -> PlaceName {
        let operand = self.read(state, func, expr);
        self.fresh_place(state, operand, expr.ty, expr.span)
    }

    pub(crate) fn value_reg(&mut self, state: &mut FnState, func: &HirFunc, expr: &HirExpr) -> Reg {
        let operand = self.value(state, func, expr);
        let lir = self.lir_ty(expr.ty);
        state.reg_of(operand, &lir, expr.span)
    }

    /// Registers for several operands, spilling earlier ones when a later one
    /// branches (registers do not cross blocks).
    pub(crate) fn regs(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        exprs: &[HirExpr],
    ) -> Vec<Reg> {
        let mut operands = Vec::with_capacity(exprs.len());
        for (index, expr) in exprs.iter().enumerate() {
            let operand = self.value(state, func, expr);
            let later_branches = exprs[index + 1..].iter().any(|later| self.branches(later));
            let operand = match operand {
                LirOperand::Reg(_) if later_branches => {
                    let place = self.tmp(state, expr.ty, expr.span);
                    state.emit(LirInst::CopyPlace {
                        src: operand,
                        dst: place.clone(),
                        span: expr.span,
                    });
                    LirOperand::Place(place)
                }
                other => other,
            };
            operands.push(operand);
        }
        operands
            .into_iter()
            .zip(exprs)
            .map(|(operand, expr)| {
                let lir = self.lir_ty(expr.ty);
                state.reg_of(operand, &lir, expr.span)
            })
            .collect()
    }

    /// Evaluates an expression without taking ownership: a fresh aggregate
    /// value stays registered for its statement's drop.
    pub(crate) fn value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
    ) -> LirOperand {
        let operand = self.value_of(state, func, expr);
        if let (LirOperand::Place(place), 1..) = (&operand, expr.lasts) {
            Self::outlive(state, place, expr.lasts);
        }
        operand
    }

    #[allow(clippy::too_many_lines)]
    fn value_of(&mut self, state: &mut FnState, func: &HirFunc, expr: &HirExpr) -> LirOperand {
        let span = expr.span;
        let lir = self.lir_ty(expr.ty);
        match &expr.kind {
            HirExprKind::Local(id) => match state.places.get(id) {
                Some(place) => LirOperand::Place(place.clone()),
                None => lilac_error::bug!(span, "use of an undeclared local"),
            },
            HirExprKind::Field { base, index } if base.is_place() => {
                self.field_value(state, func, base, *index, lir, span)
            }
            HirExprKind::Field { .. } | HirExprKind::Deref(_) | HirExprKind::Global(_) => {
                let place = self.place_of(state, func, expr);
                state.read_place(&place, &lir, span)
            }
            HirExprKind::Never(call) => {
                let HirExprKind::Call { callee, args, .. } = &call.kind else {
                    lilac_error::bug!(span, "a `never` that is no call");
                };
                self.emit_call(state, func, callee, args, &[], span);
                state.end(LirTerm::Unreachable { span });
                self.never_value(state, expr.ty, span)
            }
            HirExprKind::Move(inner) => {
                // The bits move into a temporary the statement owns until
                // something takes it; the place is empty after.
                let place = self.place_of(state, func, inner);
                let moved = self.tmp(state, expr.ty, span);
                state.read_into(&place, &lir, &moved, span);
                self.own_temp(state, &moved, expr.ty);
                Self::mark_expr(state, func, inner, false);
                LirOperand::Place(moved)
            }
            HirExprKind::Int(bits) => state.constant(LirConst::Int(*bits), lir, span),
            HirExprKind::Float(bits) => state.constant(LirConst::Float(*bits), lir, span),
            HirExprKind::Str(bytes) => {
                LirOperand::Place(self.byte_buffer_place(state, bytes, span))
            }
            HirExprKind::Struct(values) => self.struct_value(state, func, expr, values),
            HirExprKind::Variant { index, payload } => {
                self.variant_value(state, func, expr, *index, payload.as_deref())
            }
            HirExprKind::Tag(either) => self.tag_value(state, func, either, expr.ty, span),
            HirExprKind::IsTag { number, either } => {
                self.is_tag_value(state, func, number, TypeRef::value(*either), span)
            }
            HirExprKind::FromTag(number) => self.build_from_tag(state, func, number, expr.ty, span),
            HirExprKind::Call { callee, args, rest } => {
                self.call_value(state, func, expr, callee, args, rest)
            }
            HirExprKind::FuncRef(key) => {
                let reg = state.reg();
                state.emit(LirInst::AddrFunc {
                    func: self.symbol(key),
                    dst: reg.clone(),
                    ty: LirTy::opaque_ref(),
                    span,
                });
                LirOperand::Reg(reg)
            }
            HirExprKind::RefOf(inner) => self.ref_value(state, func, inner, lir, span),
            HirExprKind::Retype(inner) => {
                let operand = self.value(state, func, inner);
                let reg = state.reg();
                state.emit(LirInst::CopyReg {
                    src: operand,
                    dst: reg.clone(),
                    ty: lir,
                    span,
                });
                LirOperand::Reg(reg)
            }
            HirExprKind::PartsEq(lhs, rhs) => self.parts_eq(state, func, lhs, rhs, span),
            HirExprKind::Eq(lhs, rhs) if !self.lir_ty(lhs.ty).compares_as_one() => {
                self.aggregate_eq(state, func, lhs, rhs, span)
            }
            HirExprKind::Eq(lhs, rhs) => {
                let regs = self.regs(state, func, &[(**lhs).clone(), (**rhs).clone()]);
                let reg = state.reg();
                state.emit(LirInst::Arith {
                    op: ArithOp::Eq,
                    lhs: regs[0].clone(),
                    rhs: regs[1].clone(),
                    dst: reg.clone(),
                    ty: LirTy::Bit(8),
                    span,
                });
                LirOperand::Reg(reg)
            }
            // `not c` is `c == 0`: a condition is true when it is nonzero.
            HirExprKind::Not(inner) => {
                let regs = self.regs(state, func, &[(**inner).clone()]);
                let zero = state.constant(LirConst::Int(0), LirTy::Bit(8), span);
                let zero = state.reg_of(zero, &LirTy::Bit(8), span);
                let reg = state.reg();
                state.emit(LirInst::Arith {
                    op: ArithOp::Eq,
                    lhs: regs[0].clone(),
                    rhs: zero,
                    dst: reg.clone(),
                    ty: LirTy::Bit(8),
                    span,
                });
                LirOperand::Reg(reg)
            }
            HirExprKind::Bind {
                locals,
                value,
                body,
                drops,
            } => self.bind_value(state, func, locals, value, body, drops),
            HirExprKind::Then {
                slot,
                value,
                effects,
            } => self.then_value(state, func, *slot, value, effects),
            HirExprKind::If { cond, then, els } => {
                self.if_value(state, func, expr, cond, then, els)
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => self.lower_match_value(state, func, expr, scrutinee, arms, els),
            HirExprKind::Logic { and, lhs, rhs } => {
                self.logic_value(state, func, expr, *and, lhs, rhs)
            }
            HirExprKind::Format(format) => self.format_value(state, func, expr, format),
            HirExprKind::Const(def) => match self.hir.consts.get(def) {
                Some(value) => {
                    let Some(own) = self.hir.const_frames.get(def) else {
                        return self.value(state, func, value);
                    };
                    // What it captures has numbers of its own, which are others' in `func`.
                    let places = std::mem::take(&mut state.places);
                    for (_, flag) in &own.flags {
                        let place = self.declare(state, own, *flag);
                        state.emit(LirInst::Zero { place, span });
                    }
                    let value = self.value(state, own, value);
                    state.places = places;
                    value
                }
                None => lilac_error::bug!(span, "use of an unchecked constant"),
            },
            HirExprKind::SizeOf(ty) => {
                let (size, _) = self.size_align(*ty);
                state.constant(LirConst::Int(size), lir, span)
            }
            HirExprKind::AlignOf(ty) => {
                let (_, align) = self.size_align(*ty);
                state.constant(LirConst::Int(align), lir, span)
            }
            HirExprKind::Unset => {
                lilac_error::bug!(span, "a value that is not there yet was read")
            }
            HirExprKind::Unanswered => {
                lilac_error::bug!(span, "an unanswered reflection test reached lowering")
            }
            HirExprKind::Assumed { .. } | HirExprKind::AssumedVariant { .. } => {
                lilac_error::bug!(span, "a reflection test's stand-in reached lowering")
            }
            HirExprKind::CompileError { msg, msg_span } => {
                state.emit(LirInst::CompileError {
                    msg: msg.clone(),
                    msg_span: *msg_span,
                    call_span: span,
                });
                let ty = if expr.ty.is_error() {
                    Builtin::Bit8.value()
                } else {
                    expr.ty
                };
                LirOperand::Place(self.tmp(state, ty, span))
            }
            HirExprKind::Poison => lilac_error::bug!(span, "lowering poisoned HIR"),
        }
    }

    /// The size and alignment of `ty`, in bytes.
    pub(crate) fn size_align(&self, ty: TypeRef) -> (u64, u64) {
        let sized = self.lir_size_align(&self.lir_ty(ty));
        (sized.size, sized.align)
    }

    /// A field of a place, read straight out of it: a scalar into a
    /// register, an aggregate through its address into a fresh place.
    fn field_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        base: &HirExpr,
        index: u32,
        lir: LirTy,
        span: Span,
    ) -> LirOperand {
        let base_place = self.place_of(state, func, base);
        let (name, ty) = self.field_name(base.ty.id, index);
        if !lir.is_scalar() {
            let field = self.field_place(state, &base_place, index, &name, ty, span);
            return state.read_place(&field, &lir, span);
        }
        let reg = state.reg();
        state.emit(LirInst::Field {
            obj: base_place.name().to_owned(),
            name,
            idx: index,
            dst: reg.clone(),
            ty: lir,
            span,
        });
        LirOperand::Reg(reg)
    }

    /// `==` on an aggregate: `@memcmp` over the bytes of both sides' places,
    /// compared with zero. Equality is over every byte, padding included
    /// (`SPEC.md` §8), which byte-exact copies keep deterministic. A side
    /// that is a place is compared where it is, never copied.
    fn aggregate_eq(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        lhs: &HirExpr,
        rhs: &HirExpr,
        span: Span,
    ) -> LirOperand {
        let left = self.place_of(state, func, lhs);
        let right = self.place_of(state, func, rhs);
        let left = self.ref_place(state, &left, lhs.ty, span);
        let right = self.ref_place(state, &right, rhs.ty, span);
        LirOperand::Reg(self.bytes_equal(state, left, right, lhs.ty, span))
    }

    /// A call's result: an intrinsic's value, or a temporary the call
    /// writes (none for a call of error type).
    fn call_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
        callee: &HirCallee,
        args: &[HirExpr],
        rest: &[TypeRef],
    ) -> LirOperand {
        let span = expr.span;
        if let HirCallee::Intrinsic(intrinsic) = callee {
            return self.lower_intrinsic(state, func, *intrinsic, args, expr.ty, span);
        }
        if expr.ty.is_error() {
            self.emit_call(state, func, callee, args, &[], span);
            return LirOperand::Reg(Reg::default());
        }
        let out = self.tmp(state, expr.ty, span);
        let mut outs = vec![out.clone()];
        outs.extend(rest.iter().map(|ty| self.tmp(state, *ty, span)));
        self.emit_call(state, func, callee, args, &outs, span);
        self.own_temp(state, &out, expr.ty);
        self.own_rest(state, &outs[1..], rest);
        LirOperand::Place(out)
    }

    /// Registers the outs nothing binds as temps, dropped at the end of the
    /// statement.
    pub(crate) fn own_rest(&mut self, state: &mut FnState, places: &[PlaceName], tys: &[TypeRef]) {
        for (place, ty) in places.iter().zip(tys) {
            self.own_temp(state, place, *ty);
        }
    }

    /// An object literal: a zeroed temporary with each field stored.
    fn struct_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
        values: &[HirExpr],
    ) -> LirOperand {
        let span = expr.span;
        let place = self.tmp(state, expr.ty, span);
        state.emit(LirInst::Zero {
            place: place.clone(),
            span,
        });
        let is_array = self.elements_of(expr.ty).is_some();
        for (index, value) in values.iter().enumerate() {
            let operand = self.read(state, func, value);
            if is_array {
                let element = self.element_place(state, &place, expr.ty, index as u64, value.span);
                state.write(&element, operand, value.span);
                continue;
            }
            let index = u32::try_from(index).unwrap_or(u32::MAX);
            let (name, _) = self.field_name(expr.ty.id, index);
            state.emit(LirInst::StoreField {
                value: operand,
                obj: place.clone(),
                name,
                idx: index,
                span: value.span,
            });
        }
        self.own_temp(state, &place, expr.ty);
        LirOperand::Place(place)
    }

    /// The place of element `index` of the array at `place`, a `ty`.
    fn element_place(
        &mut self,
        state: &mut FnState,
        place: &PlaceName,
        ty: TypeRef,
        index: u64,
        span: Span,
    ) -> Place {
        let Some((elem, _)) = self.elements_of(ty) else {
            lilac_error::bug!(span, "an element of no array");
        };
        let elem_ty = self.lir_ty(elem).to_ref();
        let array = state.reg();
        state.emit(LirInst::Addr {
            place: place.clone(),
            dst: array.clone(),
            ty: self.lir_ty(ty).to_ref(),
            span,
        });
        let at = state.constant(LirConst::Int(index), LirTy::BitNative, span);
        let at = state.reg_of(at, &LirTy::BitNative, span);
        let reg = state.reg();
        state.emit(LirInst::ElemAddr {
            array,
            index: at,
            dst: reg.clone(),
            ty: elem_ty.clone(),
            span,
        });
        let holder = state.tmp_lir(elem_ty, span);
        state.emit(LirInst::CopyPlace {
            src: LirOperand::Reg(reg),
            dst: holder.clone(),
            span,
        });
        Place::Indirect(holder)
    }

    /// A variant: a zeroed temporary with its tag, and payload if any.
    fn variant_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
        index: u32,
        payload: Option<&HirExpr>,
    ) -> LirOperand {
        let span = expr.span;
        let place = self.tmp(state, expr.ty, span);
        state.emit(LirInst::Zero {
            place: place.clone(),
            span,
        });
        // A `tagless either` has no tag: the zeroed bytes and the payload.
        match self.layout(expr.ty.id) {
            Some(layout @ Layout::Enum { tag, .. }) => {
                let number = layout.tag_number(index);
                let tag_ty = self.lir_ty(TypeRef::value(*tag));
                let reg = state.reg();
                state.emit(LirInst::Const {
                    dst: reg.clone(),
                    value: LirConst::Int(number),
                    ty: tag_ty,
                    span,
                });
                state.emit(LirInst::StoreField {
                    value: LirOperand::Reg(reg),
                    obj: place.clone(),
                    name: "tag".to_owned(),
                    idx: 0,
                    span,
                });
            }
            Some(Layout::Union { .. }) => {}
            _ => lilac_error::bug!(span, "variant of a non-either"),
        }
        if let Some(payload) = payload {
            let (field, name) = self.payload_field(expr.ty.id, index);
            let operand = self.read(state, func, payload);
            state.emit(LirInst::StoreField {
                value: operand,
                obj: place.clone(),
                name,
                idx: field,
                span,
            });
        }
        self.own_temp(state, &place, expr.ty);
        LirOperand::Place(place)
    }

    /// `ref place`: the place's address.
    fn ref_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        inner: &HirExpr,
        lir: LirTy,
        span: Span,
    ) -> LirOperand {
        let place = self.place_of(state, func, inner);
        Self::address_of(state, &place, lir, span)
    }

    /// The address of `place`, as a `lir` register: a direct place's
    /// `addr`, or the pointer an indirect one holds.
    pub(crate) fn address_of(
        state: &mut FnState,
        place: &Place,
        lir: LirTy,
        span: Span,
    ) -> LirOperand {
        let reg = state.reg();
        match place {
            Place::Direct(name) => state.emit(LirInst::Addr {
                place: name.clone(),
                dst: reg.clone(),
                ty: lir,
                span,
            }),
            Place::Indirect(name) => state.emit(LirInst::CopyReg {
                src: LirOperand::Place(name.clone()),
                dst: reg.clone(),
                ty: lir,
                span,
            }),
        }
        LirOperand::Reg(reg)
    }

    /// An f-string: each hole's `ref` evaluated in order, then one
    /// `format` of its template (shared by every identical f-string).
    fn format_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
        format: &HirFormat,
    ) -> LirOperand {
        let span = expr.span;
        let values: Vec<HirExpr> = format.holes.iter().map(|hole| hole.value.clone()).collect();
        let holes = self.regs(state, func, &values);
        let template = self.intern_format(format, span);
        let place = self.tmp(state, expr.ty, span);
        state.emit(LirInst::Format {
            template,
            holes,
            dst: place.clone(),
            span,
        });
        LirOperand::Place(place)
    }

    /// The template of `format`: its pieces and each hole's formatter,
    /// named `fmtN` in first-use order, so snapshots are stable.
    fn intern_format(&mut self, format: &HirFormat, span: Span) -> Symbol {
        let formats: Vec<Symbol> = format
            .holes
            .iter()
            .map(|hole| match &hole.format {
                HirCallee::Func(key) => self.symbol(key),
                _ => lilac_error::bug!(span, "a stand-in `@format` reached lowering"),
            })
            .collect();
        self.intern_template(&format.pieces, formats, span)
    }

    /// The template of `pieces` and `formats`, shared by every identical
    /// one.
    pub(crate) fn intern_template(
        &mut self,
        pieces: &[Vec<u8>],
        formats: Vec<Symbol>,
        span: Span,
    ) -> Symbol {
        let template = (pieces.to_vec(), formats);
        if let Some(existing) = self.format_names.get(&template) {
            return existing.clone();
        }

        let name = Symbol::new(format!("fmt{}", self.module.formats.len()));
        self.module.formats.push(LirFormat {
            name: name.clone(),
            pieces: template.0.clone(),
            formats: template.1.clone(),
            span,
        });
        self.format_names.insert(template, name.clone());
        name
    }

    pub(crate) fn intern_data(&mut self, bytes: &[u8]) -> Symbol {
        if let Some(existing) = self.data_names.get(bytes) {
            return existing.clone();
        }

        let name = Symbol::new(format!("c{}", self.module.data.len()));
        self.module.data.push(LirData {
            name: name.clone(),
            bytes: bytes.to_vec(),
            span: Span::dummy(),
        });
        self.data_names.insert(bytes.to_vec(), name.clone());
        name
    }
}
