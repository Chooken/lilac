//! A `match` value that is a table: an index matched with 0, 1, 2, … where
//! every arm is a constant (`@test_*` and `@layout_*` are such). It lowers
//! to one bounds check and one read of a global holding the arms' values,
//! in place of a comparison per arm.

use lilac_hir::{HirExpr, HirExprKind, HirFunc, HirPattern, HirValueArm};
use lilac_ir::{
    AddressTarget, ArithOp, LirAddress, LirConst, LirGlobal, LirInst, LirOperand, LirTerm, LirTy,
    PlaceName, Symbol,
};
use lilac_span::Span;

use crate::{FnState, Lower, Place};

/// With fewer arms than this the comparisons are as good.
const FEWEST_ARMS: usize = 4;

impl Lower<'_> {
    /// Whether `arms` over `scrutinee` are a table.
    pub(crate) fn is_table(&self, scrutinee: &HirExpr, arms: &[HirValueArm]) -> bool {
        let is_entry = |(position, arm): (usize, &HirValueArm)| {
            matches!(arm.pattern, HirPattern::Int(value) if value == position as u64)
                && arm.capture.is_none()
                && arm.drops.is_empty()
                && matches!(
                    arm.value.kind,
                    HirExprKind::Int(_) | HirExprKind::Str(_) | HirExprKind::FuncRef(_)
                )
        };
        arms.len() >= FEWEST_ARMS
            && !scrutinee.ty.is_ref
            && self.lir_ty(scrutinee.ty) == LirTy::BitNative
            && arms.iter().enumerate().all(is_entry)
    }

    /// The arm `scrutinee` picks, read from the arms' table, or `els`.
    pub(crate) fn table_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        scrutinee: &HirExpr,
        arms: &[HirValueArm],
        els: &HirExpr,
        result: &PlaceName,
    ) {
        let span = els.span;
        let elem = self.lir_ty(els.ty);
        let table = self.add_table(arms, &elem, span);
        // A register lives in its block, so the index crosses the check in
        // a place.
        let index = state.tmp_lir(LirTy::BitNative, span);
        let index_reg = self.value_reg(state, func, scrutinee);
        state.emit(LirInst::CopyPlace {
            src: LirOperand::Reg(index_reg.clone()),
            dst: index.clone(),
            span,
        });
        let count = state.reg();
        state.emit(LirInst::Const {
            dst: count.clone(),
            value: LirConst::Int(arms.len() as u64),
            ty: LirTy::BitNative,
            span,
        });
        let is_inside = state.reg();
        state.emit(LirInst::Arith {
            op: ArithOp::ILtU,
            lhs: index_reg,
            rhs: count,
            dst: is_inside.clone(),
            ty: LirTy::Bit(8),
            span,
        });
        let (inside, past, join) = (state.label(), state.label(), state.label());
        state.end(LirTerm::BranchIf {
            cond: is_inside,
            then: inside.clone(),
            els: Some(past.clone()),
            span,
        });

        state.at(inside);
        let index = state.reg_of(LirOperand::Place(index), &LirTy::BitNative, span);
        let (array, address) = (state.reg(), state.reg());
        let array_ty = LirTy::Array(Box::new(elem.clone()), arms.len() as u64);
        state.emit(LirInst::AddrGlobal {
            global: table,
            dst: array.clone(),
            ty: array_ty.to_ref(),
            span,
        });
        let pointer = elem.clone().to_ref();
        state.emit(LirInst::ElemAddr {
            array,
            index,
            dst: address.clone(),
            ty: pointer.clone(),
            span,
        });
        let holder = state.tmp_lir(pointer, span);
        state.emit(LirInst::CopyPlace {
            src: LirOperand::Reg(address),
            dst: holder.clone(),
            span,
        });
        state.read_into(&Place::Indirect(holder), &elem, result, span);
        state.branch(&join, span);

        state.at(past);
        self.region(state, func, els, result, true);
        state.branch(&join, span);
        state.at(join);
    }

    /// Adds the global holding the arms' values, each an `elem`.
    fn add_table(&mut self, arms: &[HirValueArm], elem: &LirTy, span: Span) -> Symbol {
        let word = u64::from(self.native_bits() / 8);
        let size = match lilac_ir::size_align(&self.layouts, elem, &self.target) {
            Some(sized) => sized.size,
            None => lilac_error::bug!(span, "`{elem}` has no size"),
        };
        let (mut init, mut addresses) = (Vec::new(), Vec::new());
        let mut offset = 0;
        for arm in arms {
            let mut number = |value: u64, size: u64| {
                if value != 0 {
                    let bytes = value.to_le_bytes().into_iter();
                    init.push((
                        offset,
                        bytes.take(usize::try_from(size).unwrap_or(0)).collect(),
                    ));
                }
            };
            match &arm.value.kind {
                HirExprKind::Int(value) => number(*value, size),
                // A `@byte_buffer` is its length, then the bytes' address.
                HirExprKind::Str(bytes) => {
                    number(bytes.len() as u64, word);
                    addresses.push(LirAddress {
                        offset: offset + word,
                        target: AddressTarget::Data(self.intern_data(bytes)),
                    });
                }
                HirExprKind::FuncRef(key) => addresses.push(LirAddress {
                    offset,
                    target: AddressTarget::Func(self.symbol(key)),
                }),
                _ => lilac_error::bug!(arm.value.span, "a table's arm is no constant"),
            }
            offset += size;
        }
        self.name_table(LirGlobal {
            name: Symbol::default(),
            ty: LirTy::Array(Box::new(elem.clone()), arms.len() as u64),
            init,
            addresses,
            thread_local: false,
            span,
        })
    }

    /// Adds `table` to the module under the next table's name.
    pub(crate) fn name_table(&mut self, table: LirGlobal) -> Symbol {
        self.tables += 1;
        let name = Symbol::new(format!("{}{}", lilac_ir::TABLE_PREFIX, self.tables));
        self.module.globals.push(LirGlobal {
            name: name.clone(),
            ..table
        });
        name
    }
}
