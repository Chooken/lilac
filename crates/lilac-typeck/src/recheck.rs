//! Checking again after an edit that left every declaration as it was
//! (`docs/roadmap.md` 22.5).
//!
//! A function's check reads what others declare, never what is in their
//! blocks. So when an edit changed nothing but blocks
//! (`lilac_module::outline`), only the functions of the edited files are
//! checked again: others in the same file moved, and say where they are. What
//! looks at the whole program (`stays.rs`, `constants.rs`, `races.rs`) runs over
//! the old bodies and the new.
//!
//! **It only ever succeeds.** With anything to report, or that it cannot
//! tell, it gives nothing, and the program is checked as a whole. So nobody
//! sees an error that a full check would word otherwise.

use lilac_error::Diags;
use lilac_hir::{FuncKey, HirCallee, HirExprKind, HirFunc, HirProgram, NameSite};
use lilac_resolve::{DefId, DefKind, Resolved};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{FileId, Span};
use lilac_ty::Types;

use crate::hooks::is_raii_hook;
use crate::state::{Declarations, GenericErrors, Lengths, TypeLayouts, Worklist};
use crate::{places, threads, Checked, Checker, Named, Options, State};

/// What a check without an error leaves for the next one.
#[derive(Clone)]
pub struct Retained {
    decls: Declarations,
    work: Worklist,
    layouts: TypeLayouts,
    lengths: Lengths,
    threads: threads::Threads,
    generics: GenericErrors,
    reads_docs: bool,
    lent: HashMap<FuncKey, Vec<places::loans::Lent>>,
    /// The bodies as they were before the passes over the whole program
    /// changed them, by their place in the program.
    originals: Vec<(usize, HirFunc)>,
    /// The generics that some instance checked, whose templates report
    /// nothing.
    instantiated: HashSet<DefId>,
}

impl std::fmt::Debug for Retained {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Retained").finish_non_exhaustive()
    }
}

impl Retained {
    /// Whether the program reads a `///` comment, so that another text there
    /// makes another program.
    #[must_use]
    pub fn reads_docs(&self) -> bool {
        self.reads_docs
    }
}

/// The definitions the program had before the generics nothing uses were
/// checked, which leave types and constants of their own.
pub(crate) struct Before {
    consts: HashSet<DefId>,
    retained: Retained,
}

impl Checker<'_> {
    /// Takes note of a checked program, when [`Options::retain`] is set, before
    /// [`Self::check_templates`] adds to it.
    pub(crate) fn before_templates(&mut self) -> Option<Before> {
        if !self.options.retain || self.has_something_to_say() {
            return None;
        }
        let retained = Retained {
            decls: self.decls.clone(),
            work: self.work.clone(),
            layouts: self.layouts.clone(),
            lengths: self.lengths.clone(),
            threads: self.threads.clone(),
            generics: self.generics.clone(),
            reads_docs: self.reads_docs,
            lent: self.lent.clone(),
            originals: std::mem::take(&mut self.originals),
            instantiated: self.instantiated(),
        };
        Some(Before {
            consts: self.out.consts.keys().copied().collect(),
            retained,
        })
    }

    /// What the next check may start from: `before`, unless there was
    /// something to report.
    pub(crate) fn retain(&mut self, before: Option<Before>) -> Option<Retained> {
        let before = before?;
        if self.has_something_to_say() {
            return None;
        }
        let consts = &mut self.out.consts;
        consts.retain(|def, _| before.consts.contains(def));
        Some(before.retained)
    }

    /// The generics that have an instance whose body was asked for.
    pub(crate) fn instantiated(&self) -> HashSet<DefId> {
        let instances = self.work.instances.iter();
        let used = instances.filter(|(_, instance)| instance.state != State::Parked);
        used.map(|(key, _)| key.def).collect()
    }
}

/// Checks `res`, which declares what the program of `last` did, where only the
/// files `edited` have other blocks. `last` is that program and what its check
/// left.
///
/// # Errors
///
/// When it takes a full check to say. It gives `last` back where a body has a
/// mistake, so that the check after it is mended can start from there.
pub fn recheck(
    res: &Resolved,
    types: &mut Types,
    options: Options,
    last: (HirProgram, Retained),
    edited: &HashSet<FileId>,
) -> Result<Checked, Option<Box<(HirProgram, Retained)>>> {
    let (mut out, mut retained) = last;
    for (index, func) in retained.originals.drain(..) {
        out.funcs[index] = func;
    }
    let funcs = std::mem::take(&mut out.funcs);
    let spare = (out.clone(), retained.clone());
    out.funcs = funcs;
    let mut diags = Diags::new();
    let mut checker = Checker::new(res, types, &mut diags, options);
    checker.out = out;
    checker.decls = retained.decls;
    checker.work = retained.work;
    checker.layouts = retained.layouts;
    checker.lengths = retained.lengths;
    checker.threads = retained.threads;
    checker.generics = retained.generics;
    checker.reads_docs = retained.reads_docs;
    checker.lent = retained.lent;

    let instantiated = &retained.instantiated;
    if !checker.can_recheck(edited, instantiated) {
        return Err(None);
    }
    let old = checker.take_functions(edited);
    let places = old.iter().map(|(place, func)| (func.key.clone(), *place));
    let places: HashMap<FuncKey, usize> = places.collect();
    let kept = checker.out.funcs.len();
    let asked = checker.recheck_bodies(edited, &places);
    if checker.has_something_to_say() {
        let (mut out, retained) = spare;
        out.funcs = std::mem::take(&mut checker.out.funcs);
        out.funcs.truncate(kept);
        for (place, func) in old {
            out.funcs.insert(place, func);
        }
        return Err(Some(Box::new((out, retained))));
    }
    if !checker.finish(&places, &asked, instantiated) {
        return Err(None);
    }

    let sigs = checker.decls.sigs.clone();
    let retained = Retained {
        instantiated: checker.instantiated(),
        decls: checker.decls,
        work: checker.work,
        layouts: checker.layouts,
        lengths: checker.lengths,
        threads: checker.threads,
        generics: checker.generics,
        reads_docs: checker.reads_docs,
        lent: checker.lent,
        originals: checker.originals,
    };
    Ok(Checked {
        hir: checker.out,
        sigs,
        templates: Vec::new(),
        bad_constants: Vec::new(),
        retained: Some(retained),
        named: Named::default(),
    })
}

impl Checker<'_> {
    /// Checks the bodies of the files `edited`, whose functions were at `old`.
    /// Gives what they asked for before.
    fn recheck_bodies(
        &mut self,
        edited: &HashSet<FileId>,
        old: &HashMap<FuncKey, usize>,
    ) -> HashSet<(FuncKey, FuncKey)> {
        drop(self.out.take_sites());
        self.out.unreachable.clear();
        self.out.needless_breaks.clear();
        self.out.repeated_types.clear();
        self.out.no_effect.clear();
        self.out.closures.clear();
        let in_edited = |span: &Span| edited.contains(&span.file);
        self.lengths.known.retain(|span, _| !in_edited(span));

        let asked = self.forget_origins(old);
        self.check_constants_of(edited);
        let mut keys: Vec<(&FuncKey, &usize)> = old.iter().collect();
        keys.sort_by_key(|(_, place)| **place);
        for (key, _) in keys {
            if let Some(instance) = self.work.instances.get_mut(key) {
                instance.state = State::Queued;
                self.work.queue.push_back(key.clone());
            }
        }
        self.finish_bodies();
        asked
    }

    /// Makes one program of the bodies checked before and now, and checks it
    /// as a whole. Whether there is nothing to report.
    fn finish(
        &mut self,
        old: &HashMap<FuncKey, usize>,
        asked: &HashSet<(FuncKey, FuncKey)>,
        instantiated: &HashSet<DefId>,
    ) -> bool {
        self.put_back(old);
        if !self.drop_unused(asked) || !self.keeps_generics(instantiated) {
            return false;
        }
        self.check_whole();
        !self.has_something_to_say()
    }

    fn has_something_to_say(&self) -> bool {
        self.cancelled()
            || !self.diags.is_empty()
            || !self.generics.failures.is_empty()
            || !self.bad_constants.is_empty()
    }

    /// Whether the functions of the files `edited` can be checked on their own:
    /// none is the program's start, which says what else is in it, and none is
    /// a generic with no instance, whose template the full check looks at.
    fn can_recheck(&self, edited: &HashSet<FileId>, instantiated: &HashSet<DefId>) -> bool {
        self.checked_ids().into_iter().all(|id| {
            let def = self.res.def(id);
            if !edited.contains(&def.file) || def.func().is_none() {
                return true;
            }
            let is_start = matches!(def.kind, DefKind::Hook(_)) && def.name == "@entry";
            let is_generic = !self.scope_of(id).is_empty();
            !is_start && (!is_generic || instantiated.contains(&id))
        })
    }

    /// Takes the functions of the files `edited` out of the program, in order,
    /// each with its place in it.
    fn take_functions(&mut self, edited: &HashSet<FileId>) -> Vec<(usize, HirFunc)> {
        let funcs = std::mem::take(&mut self.out.funcs);
        let mut old = Vec::new();
        for (index, func) in funcs.into_iter().enumerate() {
            if edited.contains(&self.res.def(func.key.def).file) {
                self.lent.remove(&func.key);
                old.push((index, func));
            } else {
                self.out.funcs.push(func);
            }
        }
        self.index_functions();
        old
    }

    fn index_functions(&mut self) {
        let funcs = self.out.funcs.iter().enumerate();
        self.work.func_index = funcs
            .map(|(index, func)| (func.key.clone(), index))
            .collect();
    }

    /// Forgets what the functions `old` asked for. Gives each instance they
    /// did, with who asked.
    fn forget_origins(&mut self, old: &HashMap<FuncKey, usize>) -> HashSet<(FuncKey, FuncKey)> {
        let mut asked = HashSet::default();
        for (key, origins) in &mut self.generics.origins {
            origins.retain(|(origin, _)| {
                let Some(origin) = origin.as_ref().filter(|origin| old.contains_key(*origin))
                else {
                    return true;
                };
                asked.insert((key.clone(), origin.clone()));
                false
            });
        }
        asked
    }

    /// Checks the constants and globals of the files `edited` again. They are
    /// as they were, but elsewhere.
    fn check_constants_of(&mut self, edited: &HashSet<FileId>) {
        let consts = self.out.consts.keys().copied();
        let globals = self.out.globals.keys().copied();
        let mut moved: Vec<DefId> = consts
            .chain(globals)
            .filter(|def| edited.contains(&self.res.def(*def).file))
            .collect();
        moved.sort_by_key(|def| def.0);
        for def in &moved {
            self.out.consts.remove(def);
        }
        for def in moved {
            if matches!(self.res.def(def).kind, DefKind::Global { .. }) {
                self.check_global(def);
            } else {
                self.ensure_const(def);
            }
        }
    }

    /// Puts each function checked again where the program had it, and new ones
    /// after all.
    fn put_back(&mut self, old: &HashMap<FuncKey, usize>) {
        let taken: HashSet<usize> = old.values().copied().collect();
        // The others are still in their order, new ones last.
        let mut free = (0..).filter(|place| !taken.contains(place));
        let mut funcs: Vec<(usize, HirFunc)> = Vec::new();
        for func in std::mem::take(&mut self.out.funcs) {
            let place = old.get(&func.key).copied().or_else(|| free.next());
            funcs.push((place.unwrap_or(usize::MAX), func));
        }

        funcs.sort_by_key(|(place, _)| *place);
        self.out.funcs = funcs.into_iter().map(|(_, func)| func).collect();
        self.index_functions();
    }

    /// Whether each generic of `instantiated` that is checked, used or not,
    /// still has an instance: one without has its template checked.
    fn keeps_generics(&self, instantiated: &HashSet<DefId>) -> bool {
        let now = self.instantiated();
        let mut lost = instantiated.iter().filter(|def| !now.contains(*def));
        lost.all(|def| self.waits_for_use(*def))
    }

    /// Drops the functions that only the old bodies asked for, given who
    /// `asked` for what. `false` when one of them turns out to be used.
    fn drop_unused(&mut self, asked: &HashSet<(FuncKey, FuncKey)>) -> bool {
        let still_asks = |(key, origin): &(FuncKey, FuncKey)| {
            let origins = self.generics.origins.get(key).into_iter().flatten();
            origins
                .into_iter()
                .any(|(by, _)| by.as_ref() == Some(origin))
        };
        if asked.iter().all(still_asks) {
            return true;
        }

        let live = self.asked_for();
        let instances = self.work.instances.iter();
        let used = instances.filter(|(_, instance)| instance.state != State::Parked);
        let dead: Vec<FuncKey> = used
            .map(|(key, _)| key)
            .filter(|key| !live.contains(*key))
            .cloned()
            .collect();
        for key in &dead {
            self.generics.origins.remove(key);
            self.lent.remove(key);
            if matches!(self.res.def(key.def).kind, DefKind::Hook(_)) {
                // It is found by its types, and checked when next used.
                if let Some(instance) = self.work.instances.get_mut(key) {
                    instance.state = State::Parked;
                }
            } else {
                self.work.instances.remove(key);
            }
        }
        // Who was asked for by one of those was no more than it was.
        let is_dead: HashSet<&FuncKey> = dead.iter().collect();
        if self.uses_any(&is_dead) {
            return false;
        }
        for origins in self.generics.origins.values_mut() {
            origins.retain(|(by, _)| by.as_ref().is_none_or(|by| !is_dead.contains(by)));
        }
        self.out.funcs.retain(|func| !is_dead.contains(&func.key));
        self.index_functions();
        true
    }

    /// Whether a function not in `dead` calls or names one that is.
    fn uses_any(&self, dead: &HashSet<&FuncKey>) -> bool {
        let mut is_used = false;
        let mut is_dead = |callee: &HirCallee| {
            is_used |= matches!(callee, HirCallee::Func(key) if dead.contains(key));
        };
        let funcs = self.out.funcs.iter();
        let live = funcs.filter(|func| !dead.contains(&func.key));
        for body in live.filter_map(|func| func.body.as_ref()) {
            body.walk_exprs(&mut |expr| match &expr.kind {
                HirExprKind::Call { callee, .. } => is_dead(callee),
                HirExprKind::FuncRef(key) => is_dead(&HirCallee::Func(key.clone())),
                HirExprKind::Format(format) => {
                    format.holes.iter().for_each(|hole| is_dead(&hole.format));
                }
                _ => {}
            });
        }
        is_used
    }

    /// The instances something asks for: a declaration, or another of them. A
    /// hook that runs unseen is asked for by its type, which stays known.
    fn asked_for(&self) -> HashSet<FuncKey> {
        let mut asks: HashMap<&FuncKey, Vec<&FuncKey>> = HashMap::default();
        let mut next: Vec<&FuncKey> = Vec::new();
        for (key, origins) in &self.generics.origins {
            if is_raii_hook(&self.res.def(key.def).name) {
                next.push(key);
            }
            for (origin, _) in origins {
                match origin {
                    Some(origin) => asks.entry(origin).or_default().push(key),
                    None => next.push(key),
                }
            }
        }

        let mut live = HashSet::default();
        while let Some(key) = next.pop() {
            if live.insert(key.clone()) {
                next.extend(asks.get(key).into_iter().flatten());
            }
        }
        live
    }
}

/// Whether the constant `def` is used only inside `blocks` (by file), and in no
/// array's length: another value of it then changes no type and no other
/// constant.
#[must_use]
pub fn is_used_in_blocks(
    def: DefId,
    uses: &[NameSite],
    retained: &Retained,
    blocks: &dyn Fn(FileId) -> Option<Vec<Span>>,
) -> bool {
    let holds = |outer: &Span, inner: Span| {
        outer.file == inner.file && outer.lo <= inner.lo && inner.hi <= outer.hi
    };
    let mut uses = uses.iter().filter(|site| site.def == def);
    uses.all(|site| {
        let is_length = retained
            .lengths
            .known
            .keys()
            .any(|span| holds(span, site.span));
        let blocks = blocks(site.span.file).unwrap_or_default();
        !is_length && blocks.iter().any(|block| holds(block, site.span))
    })
}
