//! When the ownership pass runs (`places.rs`): once every queued body has checked,
//! over all of them on several threads (`docs/roadmap.md` 22.5). It looks at one
//! body and at what the program declares, never at another body, so nothing
//! is lost by waiting.
//!
//! What it finds is reported as if it had run right after its body checked: a
//! [`Waiting`] body remembers where its errors go.

use lilac_hir::{
    FuncKey, HirBlock, HirExpr, HirExprKind, HirFunc, HirLocal, HirOld, HirStmt, LocalId,
};
use lilac_resolve::DefId;
use lilac_span::{parallel, Span};

use crate::body::FnCx;
use crate::places::Decided;
use crate::sink::{has_error, Pending};
use crate::{Checker, State};

/// A body that checked without an error, whose ownership is not settled.
#[derive(Clone)]
pub(crate) struct Waiting {
    /// Where it is in `out.funcs`.
    index: usize,
    /// What its check held.
    held: Vec<Pending>,
    /// Whether something needed the finished body before the others.
    is_decided: bool,
    /// How many diagnostics and failed instances there were when it was done.
    diagnostics: usize,
    failures: usize,
}

impl Checker<'_> {
    /// Leaves the ownership of `func`, whose check held `held`, for later.
    pub(crate) fn wait_for_ownership(&mut self, func: HirFunc, held: Vec<Pending>) {
        let index = self.record_func(func);
        self.work.waiting.push(Waiting {
            index,
            held,
            is_decided: false,
            diagnostics: self.diags.count(),
            failures: self.generics.failures.len(),
        });
    }

    /// Leaves the ownership of what the constant `def` captures for later.
    pub(crate) fn wait_for_constant(&mut self, def: DefId, fcx: FnCx, span: Span) {
        let frame = HirFunc {
            key: FuncKey::plain(def),
            params: Vec::new(),
            returns: Vec::new(),
            failure: None,
            locals: fcx.locals,
            body: None,
            inline: true,
            flags: Vec::new(),
            slots: Vec::new(),
            ruled_out: fcx.ruled_out,
            span,
        };
        self.out.const_frames.insert(def, frame);
        self.work.waiting_constants.push(def);
    }

    /// Runs the pass over the constants that wait, each as the `=>` function it would be.
    fn decide_constants(&mut self) {
        for def in std::mem::take(&mut self.work.waiting_constants) {
            let Some(value) = self.out.consts.get(&def) else {
                continue;
            };
            let mut is_wrong = false;
            value.walk(&mut |expr| is_wrong |= matches!(expr.kind, HirExprKind::Poison));
            if is_wrong {
                continue;
            }
            let (value, ty, span) = (value.clone(), value.ty, value.span);
            let Some(mut func) = self.out.const_frames.remove(&def) else {
                continue;
            };

            let out = LocalId(u32::try_from(func.locals.len()).expect("few locals"));
            func.locals.push(HirLocal {
                name: String::new(),
                ty,
                span,
            });
            func.returns.push(out);
            func.body = Some(HirBlock {
                stmts: vec![HirStmt::Assign {
                    place: HirExpr::new(ty, span, HirExprKind::Local(out)),
                    value,
                    old: HirOld::Full,
                }],
                span,
            });

            let decided = self.with_copy_rules(|rules, c| c.decide_places(&mut func, rules));
            let held = self.keep_lent(&func.key, decided);
            self.report(held);
            let first = func
                .body
                .take()
                .and_then(|body| body.stmts.into_iter().next());
            if let Some(HirStmt::Assign { value, .. }) = first {
                self.out.consts.insert(def, value);
            }
            self.out.const_frames.insert(def, func);
        }
    }

    /// Adds `func` to the program. Gives its place.
    pub(crate) fn record_func(&mut self, func: HirFunc) -> usize {
        let index = self.out.funcs.len();
        self.work.func_index.insert(func.key.clone(), index);
        self.out.funcs.push(func);
        index
    }

    /// Runs the pass over the function `key` now, when it waits: something reads
    /// its body before the others are checked. What it finds waits on.
    pub(crate) fn decide_early(&mut self, key: &FuncKey) {
        let Some(&index) = self.work.func_index.get(key) else {
            return;
        };
        let is_it = |waiting: &Waiting| waiting.index == index && !waiting.is_decided;
        let Some(place) = self.work.waiting.iter().position(is_it) else {
            return;
        };

        let mut funcs = std::mem::take(&mut self.out.funcs);
        let func = &mut funcs[index];
        let decided = self.with_copy_rules(|rules, c| c.decide_places(func, rules));
        self.out.funcs = funcs;
        let held = self.keep_lent(key, decided);
        let waiting = &mut self.work.waiting[place];
        waiting.is_decided = true;
        waiting.held.extend(held);
    }

    /// Runs the pass over every body that waits, and settles each in the order
    /// they were checked.
    pub(crate) fn decide_ownership(&mut self) {
        self.decide_constants();
        let waiting = std::mem::take(&mut self.work.waiting);
        if waiting.is_empty() {
            return;
        }

        let mut decided = self.decide_all(&waiting).into_iter();
        let (mut diagnostics, mut failures) = (0, 0);
        for waiting in waiting {
            let key = self.out.funcs[waiting.index].key.clone();
            let mut held = waiting.held;
            if !waiting.is_decided {
                let decided = decided.next().unwrap_or_default();
                held.extend(self.keep_lent(&key, decided));
            }
            if has_error(&held) {
                if let Some(instance) = self.work.instances.get_mut(&key) {
                    instance.state = State::BodyFailed;
                }
            }

            let (shown, failed) = (self.diags.count(), self.generics.failures.len());
            self.settle(&key, held);
            let new = self.diags.count() - shown;
            self.diags.move_last(new, waiting.diagnostics + diagnostics);
            diagnostics += new;
            let new = self.generics.failures.len() - failed;
            self.generics.failures[waiting.failures + failures..].rotate_right(new);
            failures += new;
        }
    }

    /// The pass over the bodies of `waiting` not decided yet, in order.
    fn decide_all(&mut self, waiting: &[Waiting]) -> Vec<Decided> {
        let mut funcs = std::mem::take(&mut self.out.funcs);
        let open = waiting.iter().filter(|waiting| !waiting.is_decided);
        let mut open = open.map(|waiting| waiting.index).peekable();
        // Both are in the order the bodies were checked in.
        let bodies = funcs.iter_mut().enumerate();
        let bodies = bodies.filter(|(index, _)| open.next_if_eq(index).is_some());
        let mut bodies: Vec<&mut HirFunc> = bodies.map(|(_, func)| func).collect();

        let checker = &*self;
        let decided = parallel::change(&mut bodies, |_, bodies| {
            let mut rules = checker.layouts.copying.clone();
            let bodies = bodies.iter_mut();
            let decided = bodies.map(|func| {
                if checker.cancelled() {
                    return Decided::default();
                }
                checker.decide_places(func, &mut rules)
            });
            decided.collect::<Vec<_>>()
        });
        self.out.funcs = funcs;
        decided.into_iter().flatten().collect()
    }

    /// Keeps what `key`'s exclusive values have during calls. Gives the rest.
    pub(crate) fn keep_lent(&mut self, key: &FuncKey, decided: Decided) -> Vec<Pending> {
        if !decided.lent.is_empty() {
            self.lent.insert(key.clone(), decided.lent);
        }
        decided.held
    }
}
