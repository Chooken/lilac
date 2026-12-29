//! Constants once the program has checked: what the evaluator
//! (`lilac-const`) reads from the checker, and the walk that records each
//! known condition on the HIR and finds what fails whenever it runs.

use lilac_const::{Answers, BadKind, Evaluator, Facts};
use lilac_error::{codes, Diagnostic};
use lilac_hir::{EqualityHook, FuncKey, HirExpr, HirFunc, Layout};
use lilac_layout::SizeAlign;
use lilac_resolve::DefId;
use lilac_span::parallel;
use lilac_span::Span;
use lilac_target::Target;
use lilac_ty::{TypeId, TypeKind, TypeRef, Types};

use crate::{Checker, State};

/// A constant mistake: an operation that fails whenever it runs, or a
/// global's initializer with no value. The driver reports them, since the
/// calls that reach one are known only once the program is lowered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadConstant {
    /// The function instance holding it; `None` in a constant or a global.
    pub func: Option<FuncKey>,
    /// Where it is.
    pub span: Span,
    /// What is wrong.
    pub kind: BadKind,
}

impl BadConstant {
    /// The error, without the calls that reach it.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        match &self.kind {
            BadKind::Index { index, len } => Diagnostic::error(
                codes::E037,
                format!("index {index} is out of bounds for an array of length {len}"),
            )
            .label(self.span, true, format!("the last index is {}", len - 1)),
            BadKind::Panic(panic) => Diagnostic::error(codes::E085, panic.message()).label(
                self.span,
                true,
                panic.label(),
            ),
            BadKind::Global => {
                Diagnostic::error(codes::E038, "a global's initializer must be constant")
                    .label(self.span, true, "not a constant expression")
                    .help("assign it at run time instead, or leave the global zeroed: `name: Type`")
            }
            BadKind::ThreadLocal => Diagnostic::error(
                codes::E038,
                "a global's initializer must be constant",
            )
            .label(self.span, true, "this refers to a `thread_local`")
            .note("each thread has its own, so its address is not known before the program runs"),
        }
    }
}

impl Facts for Checker<'_> {
    fn types(&self) -> &Types {
        self.types
    }

    fn target(&self) -> &Target {
        &self.options.target
    }

    fn func(&self, key: &FuncKey) -> Option<&HirFunc> {
        self.out.funcs.get(*self.work.func_index.get(key)?)
    }

    fn constant(&self, def: DefId) -> Option<&HirExpr> {
        self.out.consts.get(&def)
    }

    fn layout(&self, id: TypeId) -> Option<&Layout> {
        self.out.layouts.get(&id)
    }

    fn size_align(&self, ty: TypeRef) -> Option<SizeAlign> {
        let known = ty.is_ref
            || match self.types.kind(ty.id) {
                TypeKind::Object(_) | TypeKind::Instance { .. } | TypeKind::Array { .. } => {
                    self.layouts.sizes.contains_key(&ty.id)
                }
                TypeKind::Vector { .. } => !self.types.contains_param(ty.id),
                TypeKind::Unknown | TypeKind::Param { .. } | TypeKind::Error => false,
                _ => true,
            };
        known.then(|| self.size_of_laid_out(ty))
    }

    fn equality(&self, id: TypeId) -> Option<&EqualityHook> {
        self.out.equality.get(&id)
    }

    fn has_own_hook(&self, id: TypeId) -> bool {
        self.raii_hook("@on_drop", id).is_some() || self.raii_hook("@on_copy", id).is_some()
    }
}

impl Checker<'_> {
    /// Walks every body that checked, once all have: what is known goes on
    /// the HIR for lowering, and the mistakes to [`Checker::bad_constants`].
    /// In a program with errors a condition may have no value because of
    /// one, so the code behind it is left alone.
    pub(crate) fn check_constants(&mut self) {
        let unsure = !self.generics.failures.is_empty() || self.has_errors();
        for value in self.out.consts.values_mut() {
            value.number();
        }
        let mut defs: Vec<DefId> = self.out.consts.keys().copied().collect();
        defs.sort_by_key(|def| def.0);
        let mut globals: Vec<DefId> = self.out.globals.keys().copied().collect();
        globals.sort_by_key(|def| def.0);

        let eval = Evaluator::new(&*self);
        let mut bad = Vec::new();
        let mut found = |func: Option<&FuncKey>, answers: &mut Answers| {
            bad.extend(answers.bad.drain(..).map(|bad| BadConstant {
                func: func.cloned(),
                span: bad.span,
                kind: bad.kind,
            }));
        };
        let mut consts = Vec::new();
        for def in defs {
            let mut answers = eval.answers_of(&self.out.consts[&def], unsure);
            found(None, &mut answers);
            consts.push((def, answers.known));
        }
        let mut inits = Vec::new();
        for def in globals {
            let Some(value) = &self.out.globals[&def].value else {
                continue;
            };
            let kind = match eval.global_constant(value) {
                Ok(constant) if constant.names_global(&|def| self.is_thread_local(def)) => {
                    BadKind::ThreadLocal
                }
                Ok(constant) => {
                    inits.push((def, constant));
                    continue;
                }
                // A division that panics is the reason: `E085`, not `E038`.
                Err(Some(panic)) => BadKind::Panic(panic),
                Err(None) if unsure => continue,
                Err(None) => BadKind::Global,
            };
            let mut answers = Answers::default();
            answers.bad.push(lilac_const::Bad {
                span: value.span,
                kind,
            });
            found(None, &mut answers);
        }
        let mut funcs = Vec::new();
        let checker = &*self;
        let all = parallel::each(
            self.out.funcs.len(),
            || Evaluator::new(checker),
            |eval, index| checker.body_answers(eval, &checker.out.funcs[index], unsure),
        );
        for (func, mut answers) in self.out.funcs.iter().zip(all) {
            found(Some(&func.key), &mut answers);
            funcs.push(answers.known);
        }

        self.bad_constants = bad;
        for (def, known) in consts {
            if let Some(value) = self.out.consts.get_mut(&def) {
                value.walk_mut(&mut |expr| expr.known = known.get(&expr.id).copied());
            }
        }
        for (def, constant) in inits {
            if let Some(global) = self.out.globals.get_mut(&def) {
                global.constant = Some(constant);
            }
        }
        for (func, known) in self.out.funcs.iter_mut().zip(funcs) {
            if let Some(body) = &mut func.body {
                body.walk_exprs_mut(&mut |expr| expr.known = known.get(&expr.id).copied());
            }
        }
    }

    /// What is known in the body of `func`; nothing when it did not check.
    fn body_answers(&self, eval: &Evaluator<Self>, func: &HirFunc, unsure: bool) -> Answers {
        let instance = self.work.instances.get(&func.key);
        let is_checked = instance.is_some_and(|instance| instance.state == State::Done);
        match &func.body {
            Some(body) if is_checked && !self.cancelled() => eval.answers(body, unsure),
            _ => Answers::default(),
        }
    }

    /// Reports the constant mistakes of the checked template `func`: only
    /// those no argument could make right.
    pub(crate) fn check_template_constants(&mut self, func: &HirFunc) {
        let Some(body) = &func.body else {
            return;
        };
        let bad = Evaluator::new(&*self).answers(body, true).bad;
        for bad in bad {
            let bad = BadConstant {
                func: None,
                span: bad.span,
                kind: bad.kind,
            };
            self.diags.emit(bad.diagnostic());
        }
    }

    /// Whether an error was reported.
    fn has_errors(&self) -> bool {
        self.diags.error_count() > 0
    }
}
