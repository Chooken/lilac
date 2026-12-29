//! The calls of `@note` (`build.notes`, [`HirStmt::Note`](lilac_hir::HirStmt::Note)).
//!
//! While a thread runs `@note` nothing is noted on it: a noted function that it
//! calls, or that writes a value for it, would call it again without end. A
//! flag of each thread says so, tested around every call.

use lilac_hir::{HirExpr, HirExprKind, HirFunc};
use lilac_ir::{LirConst, LirGlobal, LirInst, LirOperand, LirTerm, LirTy, Symbol};
use lilac_span::Span;

use crate::intrinsics::equals_const;
use crate::{FnState, Lower, Place};

/// Whether this thread runs `@note`: a `#bit8`, 0 or 1.
const NOTING: &str = ".lilac.noting";
const FLAG: LirTy = LirTy::Bit(8);

impl Lower<'_> {
    /// `call`, unless this thread is in one already.
    pub(crate) fn lower_note(&mut self, state: &mut FnState, func: &HirFunc, call: &HirExpr) {
        let HirExprKind::Call { callee, args, .. } = &call.kind else {
            lilac_error::bug!(call.span, "a note that calls nothing");
        };
        if !state.open {
            return;
        }
        self.notes = true;
        let span = call.span;
        let flag = noting(state, span);
        let now = state.read_place(&flag, &FLAG, span);
        let now = state.reg_of(now, &FLAG, span);
        let is_free = equals_const(state, &now, 0, &FLAG, span);

        let (note, after) = (state.label(), state.label());
        state.end(LirTerm::BranchIf {
            cond: is_free,
            then: note.clone(),
            els: Some(after.clone()),
            span,
        });
        state.at(note);
        set(state, &flag, 1, span);
        self.emit_call(state, func, callee, args, &[], span);
        set(state, &flag, 0, span);
        state.branch(&after, span);
        state.at(after);
    }

    /// Adds the flag to a module that notes anything.
    pub(crate) fn add_noting(&mut self) {
        if self.notes {
            self.module.globals.push(LirGlobal {
                name: Symbol::new(NOTING),
                ty: FLAG,
                init: Vec::new(),
                addresses: Vec::new(),
                thread_local: true,
                span: Span::dummy(),
            });
        }
    }
}

/// The flag's place.
fn noting(state: &mut FnState, span: Span) -> Place {
    let address = state.reg();
    state.emit(LirInst::AddrGlobal {
        global: Symbol::new(NOTING),
        dst: address.clone(),
        ty: FLAG.to_ref(),
        span,
    });
    let holder = state.tmp_lir(FLAG.to_ref(), span);
    state.emit(LirInst::CopyPlace {
        src: LirOperand::Reg(address),
        dst: holder.clone(),
        span,
    });
    Place::Indirect(holder)
}

fn set(state: &mut FnState, flag: &Place, value: u64, span: Span) {
    let reg = state.reg();
    state.emit(LirInst::Const {
        dst: reg.clone(),
        value: LirConst::Int(value),
        ty: FLAG,
        span,
    });
    state.write(flag, LirOperand::Reg(reg), span);
}
