//! Globals across threads (`E103`; `docs/thread-globals-plan.md`, SPEC,
//! "Threads and sharing"): a global that a thread's code uses may not
//! change once a thread may be running.
//!
//! It runs last, over the finished HIR of a program that has checked, from
//! what enters it (`@entry`, or a library's exports), in four steps:
//!
//! 1. **Function values** (`races/values.rs`): which functions each call
//!    through a function value may reach, by following the values through
//!    locals, parameters, fields and tables. An exit hook and a game's
//!    `main` have one type, so the type alone would say little.
//! 2. **Summaries** ([`Summary`]): which parameters a function changes what
//!    they point at of, what its outs can change, and whether it may start
//!    a thread (`@starts_thread`).
//! 3. **Events** (`races/walk.rs`): what each body uses, changes and calls,
//!    in order, each with whether a thread may have started before it.
//! 4. **The walk from the roots** ([`Found::collect`]): a function called
//!    after a start is late as a whole. What the functions given to
//!    `@starts_thread` reach is thread code.
//!
//! What an exclusive value borrows of a global is checked where it is in the
//! function's own code (`places/loans.rs`); what the functions called
//! meanwhile do to it is checked here ([`Program::broken_loans`]).
//!
//! A change made through a `readonly`, as a lock's own methods make, is
//! none: such a type arranges its own turns. Neither is one by an
//! `@atomic_*` operation, nor one through `ref name as ref unknown`, the
//! explicit way out. So no type is named here.

mod values;
mod walk;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Deref;
use std::sync::Arc;

use lilac_error::{codes, Diagnostic};
use lilac_hir::{FuncKey, HirFunc};
use lilac_resolve::{DefId, Origin};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{parallel, Span};
use lilac_ty::{TypeId, TypeRef};

use crate::fixpoint::{self, Known};
use crate::places::loans::Lent;
use crate::Checker;
use values::Values;
use walk::{Event, What};

/// Whose memory a reference may be used to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Of {
    /// What a parameter points at.
    Param(usize),
    /// A global, or something it owns.
    Global(DefId),
    /// Memory reached by an address: whoever owns the memory knows
    /// ([`walk`]'s `owner_of`).
    Address,
}

/// What a reference may be used to change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Root {
    of: Of,
    /// Whether it points at the whole of that, not at a part.
    exact: bool,
    /// The type it was read as after it was erased (`as ref unknown`), when
    /// it was exact then. A writer's table is called with any target, so
    /// what one of its functions changes says nothing of a target of
    /// another type.
    seen_as: Option<TypeId>,
}

impl Root {
    fn new(of: Of) -> Self {
        Self {
            of,
            exact: true,
            seen_as: None,
        }
    }

    /// Something inside it.
    fn part(self) -> Self {
        Self {
            exact: false,
            ..self
        }
    }

    /// It, erased before, read as a `ty`.
    fn read_as(self, ty: TypeId) -> Self {
        Self {
            seen_as: self.seen_as.or(self.exact.then_some(ty)),
            ..self
        }
    }

    /// `inner`, of the parameter that was given `self`.
    fn then(self, inner: Root) -> Self {
        let seen_as = inner.seen_as.filter(|_| self.exact);
        Self {
            of: self.of,
            exact: self.exact && inner.exact,
            seen_as: self.seen_as.or(seen_as),
        }
    }
}

type Roots = BTreeSet<Root>;

/// What a caller has to know about a function.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Summary {
    /// The parameters it changes what they point at of.
    writes: Roots,
    /// What each out can be used to change.
    gives: Vec<Roots>,
    /// Whether it may start a thread.
    starts: bool,
}

/// The program, which every thread reads.
struct Whole<'c, 'a> {
    c: &'c Checker<'a>,
    funcs: &'c [HirFunc],
    index: HashMap<&'c FuncKey, usize>,
    values: Values,
    tests: HashSet<DefId>,
}

/// The program, and one thread's answers about its types.
struct Program<'c, 'a> {
    whole: Arc<Whole<'c, 'a>>,
    carries: RefCell<HashMap<TypeId, bool>>,
    glue: RefCell<HashMap<TypeId, Vec<usize>>>,
}

impl<'c, 'a> Deref for Program<'c, 'a> {
    type Target = Whole<'c, 'a>;

    fn deref(&self) -> &Self::Target {
        &self.whole
    }
}

impl<'c, 'a> Program<'c, 'a> {
    fn new(c: &'c Checker<'a>) -> Self {
        let funcs = c.out.funcs.as_slice();
        let index: HashMap<&FuncKey, usize> = funcs
            .iter()
            .enumerate()
            .map(|(index, func)| (&func.key, index))
            .collect();
        let values = Values::of(c, funcs, &index);
        Self::over(&Arc::new(Whole {
            c,
            funcs,
            index,
            values,
            tests: c.res.tests.iter().map(|test| test.def).collect(),
        }))
    }

    /// For another thread, which keeps answers of its own.
    fn over(whole: &Arc<Whole<'c, 'a>>) -> Self {
        Self {
            whole: Arc::clone(whole),
            carries: RefCell::default(),
            glue: RefCell::default(),
        }
    }

    /// The function `key`, when its body is known.
    fn func(&self, key: &FuncKey) -> Option<usize> {
        let index = *self.index.get(key)?;
        self.funcs[index].body.is_some().then_some(index)
    }

    /// The top-level hook `name`.
    fn hook(&self, name: &str) -> Option<usize> {
        let hook = self.c.decls.hooks.all(name).first()?;
        self.func(&hook.key)
    }

    /// Whether a value of `ty` may be used to change something elsewhere: a
    /// reference that is no `readonly`, a scoped value or a handle.
    fn carries(&self, ty: TypeRef) -> bool {
        if ty.is_ref {
            return !ty.is_readonly && !self.c.types.is_func(ty.id);
        }
        if let Some(known) = self.carries.borrow().get(&ty.id) {
            return *known;
        }
        let carries = self.c.is_scoped(ty.id) || self.c.is_handle(ty.id);
        self.carries.borrow_mut().insert(ty.id, carries);
        carries
    }

    /// Whether function `index` is a `test`.
    fn is_test(&self, index: usize) -> bool {
        self.tests.contains(&self.funcs[index].key.def)
    }

    /// Whether a `ty` owns what it points at.
    fn owns(&self, ty: TypeId) -> bool {
        self.c.raii_hook("@on_drop", ty).is_some()
    }

    /// Whether `root` can be what its global holds: one read as another
    /// type is not.
    fn is_possible(&self, root: Root) -> bool {
        let (Of::Global(def), Some(seen_as)) = (root.of, root.seen_as) else {
            return true;
        };
        let ty = self.c.decls.const_types.get(&def);
        ty.is_none_or(|ty| ty.id == seen_as) || !self.c.out.layouts.contains_key(&seen_as)
    }

    /// The `@on_drop` and `@on_copy` hooks a value of `ty` runs, its parts'
    /// too.
    fn glue(&self, ty: TypeRef) -> Vec<usize> {
        if ty.is_ref {
            return Vec::new();
        }
        if let Some(known) = self.glue.borrow().get(&ty.id) {
            return known.clone();
        }
        let mut found = Vec::new();
        let mut seen = HashSet::default();
        let mut stack = vec![ty];
        while let Some(ty) = stack.pop() {
            if ty.is_ref || !seen.insert(ty.id) {
                continue;
            }
            for name in ["@on_drop", "@on_copy"] {
                let hook = self.c.raii_hook(name, ty.id);
                found.extend(hook.and_then(|key| self.func(&key)));
            }
            stack.extend(self.c.parts_of(ty));
        }
        self.glue.borrow_mut().insert(ty.id, found.clone());
        found
    }

    /// What each function does, in order. The summaries it takes start from
    /// "nothing" and grow until none changes. `None` when the check was
    /// cancelled.
    fn events(&self) -> Option<Vec<Vec<Event>>> {
        // Most functions of a library are used by no program, so only those
        // something here asks about are walked.
        let lent = self.c.lent.keys().filter_map(|key| self.func(key));
        let asked = self.roots().chain(self.library_exports());
        let asked = asked.chain(self.ends()).chain(self.hook("@disconnect"));
        let mut reached = Callees::new(self);
        reached.add(asked.chain(lent));
        let mut done = Walked {
            summaries: vec![Summary::default(); self.funcs.len()],
            events: vec![Vec::new(); self.funcs.len()],
        };
        self.walk_all(&reached, &mut done)?;
        loop {
            let events = &done.events;
            // A function given away, or run by a thread, is called by none.
            let known = &reached.of;
            let used = events.iter().flatten().flat_map(|event| match &event.what {
                What::Call(index) => vec![*index],
                What::Start(entries) => entries.iter().copied().collect(),
                What::Use(_) | What::Change(_) => Vec::new(),
            });
            let missing: Vec<usize> = used.filter(|index| known[*index].is_none()).collect();
            if missing.is_empty() {
                return Some(done.events);
            }
            let new = reached.add(missing.into_iter());
            self.walk_from(&reached, &new, &mut done)?;
        }
    }

    /// Walks every function `reached`, each after those it calls.
    fn walk_all(&self, reached: &Callees, done: &mut Walked) -> Option<()> {
        let callees: Vec<Vec<usize>> = reached.lists();
        let known = &reached.of;
        let whole = &self.whole;
        let all = fixpoint::solve(
            &callees,
            || Program::over(whole),
            |program, others: &Known<Does>, index| {
                if known[index].is_none() || program.c.cancelled() {
                    return Does::default();
                }
                let summary_of = |index: usize| &others.of(index).summary;
                let (summary, events) = walk::walk(program, &summary_of, index);
                Does { summary, events }
            },
        );
        if self.c.cancelled() {
            return None;
        }
        for (index, does) in all.into_iter().enumerate() {
            done.summaries[index] = does.summary;
            done.events[index] = does.events;
        }
        Some(())
    }

    /// Walks the functions `new` among those `reached`, and again those that use
    /// what is new.
    fn walk_from(&self, reached: &Callees, new: &[usize], done: &mut Walked) -> Option<()> {
        let callees = reached.lists();
        let order = crate::stays::callees_first(&callees);
        let mut place = vec![0; self.funcs.len()];
        for (at, index) in order.iter().enumerate() {
            place[*index] = at;
        }
        let mut used_by: Vec<Vec<usize>> = vec![Vec::new(); self.funcs.len()];
        for (index, callees) in callees.iter().enumerate() {
            for callee in callees {
                used_by[*callee].push(place[index]);
            }
        }
        // A function given away is among nobody's callees.
        for (index, events) in done.events.iter().enumerate() {
            for event in events {
                if let What::Call(called) = event.what {
                    used_by[called].push(place[index]);
                }
            }
        }
        let mut queue: BTreeSet<usize> = new.iter().map(|index| place[*index]).collect();
        while let Some(at) = queue.pop_first() {
            if self.c.cancelled() {
                return None;
            }
            let index = order[at];
            let summaries = &done.summaries;
            let (summary, does) = walk::walk(self, &|index| &summaries[index], index);
            done.events[index] = does;
            if summary != done.summaries[index] {
                done.summaries[index] = summary;
                queue.extend(used_by[index].iter().copied());
            }
        }
        Some(())
    }

    /// `E101` for each global an exclusive value has while a function that
    /// uses it is called.
    fn broken_loans(&self, events: &[Vec<Event>]) -> Vec<Diagnostic> {
        let mut found: BTreeMap<(u32, u32, u32), Diagnostic> = BTreeMap::new();
        for (index, func) in self.funcs.iter().enumerate() {
            let Some(lent) = self.c.lent.get(&func.key) else {
                continue;
            };
            for lent in lent {
                let called = events[index].iter().filter(|event| event.span == lent.call);
                let called = called.filter_map(|event| match event.what {
                    What::Call(function) => Some(function),
                    _ => None,
                });
                if let Some(at) = use_within(events, called.collect(), lent) {
                    let site = (lent.call.file.0, lent.call.lo.0, lent.global.0);
                    found
                        .entry(site)
                        .or_insert_with(|| self.broken_loan(lent, at));
                }
            }
        }
        found.into_values().collect()
    }

    fn broken_loan(&self, lent: &Lent, at: Span) -> Diagnostic {
        let name = &self.c.res.def(lent.global).name;
        let ty = self.c.show(lent.ty);
        let holder = match &lent.holder {
            Some(holder) => format!("`{holder}`"),
            None => format!("this `{ty}`"),
        };
        let (message, label) = if lent.changes {
            (
                format!("this call uses `{name}` while {holder} has it"),
                "used here",
            )
        } else {
            (
                format!("this call may change `{name}` while {holder} reads it"),
                "changed here",
            )
        };
        let mut diagnostic = Diagnostic::error(codes::E101, message)
            .label(lent.call, true, "called here")
            .label(lent.at, false, format!("{holder} borrows `{name}` here"));
        if at != lent.call {
            diagnostic = diagnostic.label(at, false, label);
        }
        diagnostic = diagnostic.note(format!(
            "a `{ty}` has what it borrows to itself until it moves or drops"
        ));
        match self.c.exclusive_advice(lent.ty) {
            Some(advice) => diagnostic.help(advice),
            None => diagnostic,
        }
    }

    /// What enters the program with no thread running: its `@entry`, or a
    /// library's `@connect` and the project's exports. Or the functions that
    /// are checked alone, as if no thread ran before them.
    fn roots(&self) -> impl Iterator<Item = usize> + '_ {
        let hooks = ["@entry", "@test_entry", "@connect"].into_iter();
        let hooks = hooks.filter_map(|name| self.hook(name));
        let focus = self.c.options.focus.iter();
        let focus = focus.flat_map(|_| (0..self.funcs.len()).filter(|at| self.is_in_focus(*at)));
        hooks.chain(self.library_exports()).chain(focus)
    }

    fn is_in_focus(&self, index: usize) -> bool {
        let func = &self.funcs[index];
        func.body.is_some() && self.c.is_in_focus(func.key.def)
    }

    /// The project's exports, when it has no `@entry`: what a program calls
    /// a library by, in any order.
    fn library_exports(&self) -> impl Iterator<Item = usize> + '_ {
        let is_library = self.hook("@entry").is_none();
        (0..self.funcs.len()).filter(move |index| {
            let def = self.c.res.def(self.funcs[*index].key.def);
            is_library
                && def.func().is_some_and(|func| func.is_export)
                && self.c.res.origin(def.ns) == Origin::Project
        })
    }

    /// The hooks any thread's panic runs, and the main thread's end.
    fn ends(&self) -> impl Iterator<Item = usize> + '_ {
        ["@panic_head", "@compiler_print", "@exit"]
            .into_iter()
            .filter_map(|name| self.hook(name))
    }
}

/// What one function does.
#[derive(Default, PartialEq)]
struct Does {
    summary: Summary,
    events: Vec<Event>,
}

/// What is known of each function so far.
struct Walked {
    summaries: Vec<Summary>,
    /// What it does, in order.
    events: Vec<Vec<Event>>,
}

/// What each function calls, for those reached from what was asked for.
struct Callees<'p, 'c, 'a> {
    program: &'p Program<'c, 'a>,
    of: Vec<Option<Vec<usize>>>,
}

impl<'p, 'c, 'a> Callees<'p, 'c, 'a> {
    fn new(program: &'p Program<'c, 'a>) -> Self {
        Self {
            program,
            of: vec![None; program.funcs.len()],
        }
    }

    /// Adds `asked` and everything they may call. Gives those that are new.
    fn add(&mut self, asked: impl Iterator<Item = usize>) -> Vec<usize> {
        let mut new = Vec::new();
        let mut asked: Vec<usize> = asked.collect();
        let whole = &self.program.whole;
        loop {
            asked.sort_unstable();
            asked.dedup();
            asked.retain(|index| self.of[*index].is_none());
            if asked.is_empty() {
                return new;
            }
            let found = parallel::each(
                asked.len(),
                || Program::over(whole),
                |program, at| walk::callees(program, asked[at]),
            );
            let called = found.iter().flatten().copied().collect();
            for (index, callees) in asked.iter().zip(found) {
                self.of[*index] = Some(callees);
            }
            new.extend(asked);
            asked = called;
        }
    }

    /// What each calls: nothing for one not reached.
    fn lists(&self) -> Vec<Vec<usize>> {
        let lists = self.of.iter().cloned();
        lists.map(Option::unwrap_or_default).collect()
    }
}

/// Where the functions `queue`, or what they call, use what `lent` says is
/// another's; a thread one starts aside.
fn use_within(events: &[Vec<Event>], mut queue: Vec<usize>, lent: &Lent) -> Option<Span> {
    let mut seen = HashSet::default();
    while let Some(index) = queue.pop() {
        if !seen.insert(index) {
            continue;
        }
        for event in &events[index] {
            match &event.what {
                What::Use(global) if lent.changes && *global == lent.global => {
                    return Some(event.span);
                }
                What::Change(root) if root.of == Of::Global(lent.global) => {
                    return Some(event.span);
                }
                What::Call(callee) => queue.push(*callee),
                _ => {}
            }
        }
    }
    None
}

/// A change in code that no thread runs, after one may have started.
#[derive(Clone, Copy, Debug)]
struct Late {
    span: Span,
    /// What may have started one; a dummy when any call of a library, or
    /// the program's end, comes after it.
    start: Span,
}

/// What the walk from the roots found, by global.
#[derive(Debug, Default)]
struct Found {
    /// Each global some thread's code uses, and where.
    in_threads: BTreeMap<u32, Span>,
    /// Each it changes.
    changed_there: BTreeMap<u32, Span>,
    /// Each that other code changes after a start.
    changed_late: BTreeMap<u32, Late>,
    /// Each that other code uses after a start.
    used_late: BTreeMap<u32, Span>,
    /// The functions that say they start a thread.
    starters: BTreeSet<usize>,
}

impl Found {
    fn collect(program: &Program, events: &[Vec<Event>]) -> Self {
        let mut found = Found::default();
        let mut threads = BTreeSet::new();
        // Each function is walked at most twice: before a start, and after.
        let mut seen: HashMap<usize, bool> = HashMap::default();
        let roots = program.roots().map(|index| (index, None));
        let mut queue: VecDeque<(usize, Option<Span>)> = roots.collect();
        let mut ended = false;
        loop {
            let Some((index, start)) = queue.pop_front() else {
                // The program ends, and a library is called again and taken
                // out, with threads maybe still running.
                if ended || found.starters.is_empty() {
                    break;
                }
                ended = true;
                let last = program.library_exports().chain(program.ends());
                let last = last.chain(program.hook("@disconnect"));
                queue.extend(last.map(|index| (index, Some(Span::dummy()))));
                continue;
            };
            let known = seen.get(&index).copied();
            if known == Some(true) || (known == Some(false) && start.is_none()) {
                continue;
            }
            seen.insert(index, start.is_some());
            for event in &events[index] {
                let start = start.or(event.start);
                match &event.what {
                    What::Use(global) => found.late(*global, event.span, start, false),
                    What::Change(root) => {
                        if let Of::Global(global) = root.of {
                            found.late(global, event.span, start, true);
                        }
                    }
                    What::Call(callee) => queue.push_back((*callee, start)),
                    What::Start(entries) => {
                        found.starters.insert(index);
                        threads.extend(entries.iter().copied());
                    }
                }
            }
        }
        if !threads.is_empty() {
            let from = threads.into_iter().chain(program.ends()).collect();
            found.walk_threads(events, from);
        }
        found
    }

    /// Code no thread runs uses `global`, or `changes` it.
    fn late(&mut self, global: DefId, span: Span, start: Option<Span>, changes: bool) {
        let Some(start) = start else { return };
        self.used_late.entry(global.0).or_insert(span);
        if changes {
            let late = Late { span, start };
            self.changed_late.entry(global.0).or_insert(late);
        }
    }

    /// What the thread code from `queue` on does.
    fn walk_threads(&mut self, events: &[Vec<Event>], mut queue: VecDeque<usize>) {
        let mut seen = HashSet::default();
        while let Some(index) = queue.pop_front() {
            if !seen.insert(index) {
                continue;
            }
            for event in &events[index] {
                match &event.what {
                    What::Use(global) => {
                        self.in_threads.entry(global.0).or_insert(event.span);
                    }
                    What::Change(root) => {
                        if let Of::Global(global) = root.of {
                            self.in_threads.entry(global.0).or_insert(event.span);
                            self.changed_there.entry(global.0).or_insert(event.span);
                        }
                    }
                    What::Call(callee) => queue.push_back(*callee),
                    What::Start(entries) => queue.extend(entries),
                }
            }
        }
    }
}

impl Checker<'_> {
    /// Checks the program for `E103` (see the module docs). For one with no
    /// other error, once the constants are known, so an arm one rules out is
    /// not walked.
    pub(crate) fn check_races(&mut self) {
        let (broken, found, advice) = {
            let program = Program::new(self);
            let Some(events) = program.events() else {
                return;
            };
            let broken = program.broken_loans(&events);
            let found = Found::collect(&program, &events);
            // What a library says of its threads.
            let advice = found.starters.iter().find_map(|index| {
                let def = self.res.def(program.funcs[*index].key.def);
                crate::threads::last_paragraph(&def.doc.as_ref()?.text)
            });
            (broken, found, advice)
        };
        for diagnostic in broken {
            self.diags.emit(diagnostic);
        }
        for (global, used) in &found.in_threads {
            let def = DefId(*global);
            if self.is_thread_local(def) {
                continue;
            }
            let late = found.changed_late.get(global).copied();
            let there = found.changed_there.get(global).copied();
            let mut diagnostic = match (late, there) {
                (Some(late), _) => self.changes_late(def, *used, late),
                (None, Some(there)) => self.changes_there(def, there),
                (None, None) => {
                    let other = found.used_late.get(global);
                    let Some(diagnostic) =
                        other.and_then(|other| self.not_shareable(def, *used, *other))
                    else {
                        continue;
                    };
                    diagnostic
                }
            };
            if let Some(advice) = &advice {
                diagnostic = diagnostic.help(advice.clone());
            }
            let name = &self.res.def(def).name;
            diagnostic = diagnostic.help(format!(
                "`{name}: thread_local …` gives each thread one of its own"
            ));
            self.diags.emit(diagnostic);
        }
    }

    fn changes_late(&self, def: DefId, used: Span, late: Late) -> Diagnostic {
        let name = &self.res.def(def).name;
        let mut diagnostic = Diagnostic::error(
            codes::E103,
            format!("`{name}` changes while a thread may be using it"),
        )
        .label(late.span, true, "changed here");
        if used != late.span {
            diagnostic = diagnostic.label(used, false, "a thread uses it here");
        }
        if late.start != late.span && !late.start.is_dummy() {
            diagnostic = diagnostic.label(late.start, false, "threads may run from here on");
        }
        diagnostic
    }

    fn changes_there(&self, def: DefId, there: Span) -> Diagnostic {
        let name = &self.res.def(def).name;
        Diagnostic::error(
            codes::E103,
            format!("`{name}` changes in a thread while others may be using it"),
        )
        .label(there, true, "a thread changes it here")
    }

    /// Nothing changes `def` late, but its type may still not be used by two
    /// threads at once: its `@shareable` says no.
    fn not_shareable(&mut self, def: DefId, used: Span, other: Span) -> Option<Diagnostic> {
        let ty = *self.decls.const_types.get(&def)?;
        if ty.is_ref || !self.declares_unshareable(ty.id) {
            return None;
        }
        let name = &self.res.def(def).name;
        let shown = self.show(ty);
        Some(
            Diagnostic::error(
                codes::E103,
                format!("`{name}` is used by several threads, but a `{shown}` cannot be shared"),
            )
            .label(used, true, "a thread uses it here")
            .label(other, false, "and other code here, while it may run"),
        )
    }
}
