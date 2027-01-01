//! `@note` (SPEC, "Notes"): what a build calls in the files its `build.notes`
//! names, as each function and statement begins, with what the function was given and what a
//! statement made.
//!
//! Each call is a statement of its own ([`HirStmt::Note`]), made here while the
//! body is checked, and says nothing to the editor. The ownership pass passes it
//! by, so it moves nothing and keeps nothing alive. It reads only what the
//! statement before it has just set, where that lies.

use std::sync::Arc;

use lilac_ast::Stmt;
use lilac_error::{codes, Diagnostic};
use lilac_hir::{FuncKey, HirCallee, HirExpr, HirExprKind, HirStmt, Intrinsic, LocalId, NOTE_HOOK};
use lilac_resolve::{DefId, DefKind};
use lilac_span::{SourceFile, Span};
use lilac_ty::{Builtin, FuncSig, TypeId, TypeRef};

use crate::body::FnCx;
use crate::readonly::borrow;
use crate::Checker;

/// The program's `@note`s.
#[derive(Clone, Copy, Default)]
pub(crate) struct NoteHooks {
    /// The one for what begins.
    begins: Option<DefId>,
    /// The generic one, for what was made.
    made: Option<DefId>,
}

const SHAPES: &str = "`@note: function(file: @byte_buffer, line: @bit_native, \
                      column: @bit_native) nothing`, or `@note[T]` with `made: readonly T` after \
                      those";

impl Checker<'_> {
    /// Whether `def` is a `@note` outside any type, which alone may be generic.
    pub(crate) fn is_note_hook(&self, def: DefId) -> bool {
        let def = self.res.def(def);
        matches!(def.kind, DefKind::Hook(_)) && def.name == NOTE_HOOK && def.parent.is_none()
    }

    /// Takes the `@note` `def`: its shape (`E022`), and one of each (`E034`).
    pub(crate) fn collect_note(&mut self, def: DefId, waits: bool) {
        if let Some(tried) = &self.options.tried {
            if self.res.namespace_path(self.res.def(def).ns) != tried.notes {
                return;
            }
        }
        let Ok(sig) = self.sig_of(def) else {
            return;
        };
        let found = self.res.def(def);
        let is_generic = !found.generic_params.is_empty();
        if !self.note_shape_ok(def, &sig) {
            let message = format!("`{NOTE_HOOK}` must be {SHAPES}");
            let label = format!("bad `{NOTE_HOOK}` shape");
            self.diags
                .emit(Diagnostic::error(codes::E022, message).label(found.span, true, label));
            return;
        }

        let slot = if is_generic {
            &mut self.decls.notes.made
        } else {
            &mut self.decls.notes.begins
        };
        if let Some(first) = *slot {
            let first = self.res.def(first).span;
            self.diags.emit(
                Diagnostic::error(
                    codes::E034,
                    format!("this `{NOTE_HOOK}` is defined more than once in the program"),
                )
                .label(found.span, true, "defined again here")
                .label(first, false, "first defined here")
                .note("a program has one for what begins and one for what was made"),
            );
            return;
        }
        *slot = Some(def);

        if !is_generic {
            let key = FuncKey::plain(def);
            let _ = if waits {
                self.park(key, found.span)
            } else {
                self.request(key, found.span)
            };
        }
    }

    fn note_shape_ok(&mut self, def: DefId, sig: &FuncSig) -> bool {
        let generics = self.res.def(def).generic_params.len();
        let place = [
            Builtin::ByteBuffer.value(),
            Builtin::BitNative.value(),
            Builtin::BitNative.value(),
        ];
        let Some((first, rest)) = sig.params.split_at_checked(place.len()) else {
            return false;
        };
        let rest_ok = match (generics, rest) {
            (0, []) => true,
            (1, [made]) => {
                let param = self.template_args(def)[0];
                *made == TypeRef::reference_of(param.id, true) && !self.takes_value(def, 0)
            }
            _ => false,
        };
        first == place && rest_ok && sig.returns.is_empty()
    }

    /// The file of `at`, when its functions are noted: `build.notes` names it, and
    /// the body being checked is one that runs. A `@note`'s own never is.
    fn noted(&self, at: Span) -> Option<Arc<SourceFile>> {
        let file = self.options.notes.get(&at.file)?;
        let is_template = self
            .env
            .args
            .iter()
            .any(|arg| self.types.contains_param(arg.id));
        let is_note = self
            .env
            .key
            .as_ref()
            .is_some_and(|key| self.is_note_hook(key.def));
        (!is_template && !is_note).then(|| Arc::clone(file))
    }

    /// Notes that the function or statement at `at` begins.
    pub(crate) fn note_begins(&mut self, at: Span, out: &mut Vec<HirStmt>) {
        let Some(hook) = self.decls.notes.begins else {
            return;
        };
        self.push_note(FuncKey::plain(hook), at, None, out);
    }

    /// Notes what the function that begins at `at` was given: each parameter with a name, `self`
    /// too, at its name.
    ///
    /// One that is a reference says what it points at. That is a value already, unlike what a new
    /// `ref` variable may point at, or nobody could have called the function with it.
    pub(crate) fn note_given(&mut self, fcx: &FnCx, params: &[LocalId], out: &mut Vec<HirStmt>) {
        for param in params {
            if fcx.local_name(*param).is_empty() || fcx.stated.contains_key(param) {
                continue;
            }
            let at = fcx.decl_span(*param);
            let place = self.auto_deref(fcx.named(*param, at));
            self.note_value(place, at, out);
        }
    }

    /// [`Self::note_begins`] for `stmt`. A `{ }` by itself does nothing.
    pub(crate) fn note_statement(&mut self, stmt: &Stmt, out: &mut Vec<HirStmt>) {
        if !matches!(stmt, Stmt::Block(_) | Stmt::Error { .. }) {
            self.note_begins(stmt.span(), out);
        }
    }

    /// Notes what `stmt`, whose statements in `out` begin at `from`, has made:
    /// each new variable, or the place it set.
    pub(crate) fn note_made(
        &mut self,
        fcx: &FnCx,
        stmt: &Stmt,
        from: usize,
        out: &mut Vec<HirStmt>,
    ) {
        if self.options.notes.is_empty() || is_uninitialized(&out[from.min(out.len())..]) {
            return;
        }
        match stmt {
            Stmt::Let { name, span, .. } => self.note_variable(fcx, name, *span, out),
            Stmt::MultiLet { bindings, .. } => {
                for binding in bindings {
                    self.note_variable(fcx, &binding.name, binding.span, out);
                }
            }
            Stmt::Guard {
                bindings,
                target,
                span,
                ..
            } => {
                for binding in bindings {
                    self.note_variable(fcx, &binding.name, binding.span, out);
                }
                if target.is_some() {
                    self.note_set(*span, from, out);
                }
            }
            Stmt::Assign { span, .. } | Stmt::CompoundAssign { span, .. } => {
                self.note_set(*span, from, out);
            }
            _ => {}
        }
    }

    fn note_variable(&mut self, fcx: &FnCx, name: &str, at: Span, out: &mut Vec<HirStmt>) {
        let Some(local) = fcx.lookup(name) else {
            return;
        };
        // One declared as a function is a closure, or an address.
        if !fcx.stated.contains_key(&local) {
            self.note_value(fcx.named(local, at), at, out);
        }
    }

    /// Notes the place that the statement at `at` set.
    fn note_set(&mut self, at: Span, from: usize, out: &mut Vec<HirStmt>) {
        let set = out[from..].iter().rev().find_map(|stmt| match stmt {
            HirStmt::Assign { place, .. } => Some(place.clone()),
            _ => None,
        });
        let Some(place) = set else { return };
        // Reaching it again would call something again. One reached through a call
        // that is only made once is in a hidden variable (`bind_call_refs`).
        let mut asks_again = false;
        place.walk(&mut |part| {
            asks_again |= match part.kind {
                HirExprKind::Call { .. } => true,
                HirExprKind::Local(local) => out[from..].iter().any(
                    |stmt| matches!(stmt, HirStmt::Let { local: hidden, .. } if *hidden == local),
                ),
                _ => false,
            }
        });
        if !asks_again {
            self.note_value(place, at, out);
        }
    }

    /// Notes the value in `place`, unless that is no value of its own: a reference
    /// is only another name for one, and may point at one that is not made yet.
    fn note_value(&mut self, place: HirExpr, at: Span, out: &mut Vec<HirStmt>) {
        let Some(hook) = self.decls.notes.made else {
            return;
        };
        let ty = place.ty;
        let is_value = !ty.is_ref
            && !ty.is_error()
            && !self.is_scoped(ty.id)
            && !self.types.is_func(ty.id)
            && !self.types.contains_param(ty.id);
        if !is_value {
            return;
        }
        let key = FuncKey {
            def: hook,
            args: vec![ty],
        };
        let mut made = borrow(place);
        made.ty = TypeRef::reference_of(ty.id, true);
        self.push_note(key, at, Some(made), out);
    }

    fn push_note(
        &mut self,
        hook: FuncKey,
        at: Span,
        made: Option<HirExpr>,
        out: &mut Vec<HirStmt>,
    ) {
        let Some(file) = self.noted(at) else { return };
        if self.request_call(hook.clone(), at).is_err() {
            return;
        }
        let (line, column) = file.line_col(at.lo.0 as usize);
        let number = |number: usize| {
            let number = u64::try_from(number).unwrap_or(u64::MAX);
            HirExpr::new(Builtin::BitNative.value(), at, HirExprKind::Int(number))
        };
        let name = HirExprKind::Str(file.name.clone().into_bytes());
        let mut args = vec![
            HirExpr::new(Builtin::ByteBuffer.value(), at, name),
            number(line),
            number(column),
        ];
        args.extend(made);

        let call = HirExprKind::Call {
            callee: HirCallee::Func(hook),
            args,
            rest: Vec::new(),
        };
        out.push(HirStmt::Note(HirExpr::new(
            TypeRef::value(TypeId::ERROR),
            at,
            call,
        )));
    }
}

/// Whether `stmts` set something to `@uninitialized()`, which nobody may read yet.
fn is_uninitialized(stmts: &[HirStmt]) -> bool {
    stmts.iter().any(|stmt| {
        let (HirStmt::Let { value, .. } | HirStmt::Assign { value, .. }) = stmt else {
            return false;
        };
        matches!(
            value.kind,
            HirExprKind::Call {
                callee: HirCallee::Intrinsic(Intrinsic::Uninitialized),
                ..
            }
        )
    })
}
