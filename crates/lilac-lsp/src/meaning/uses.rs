//! Where something is used and who changes it (`lilac/uses`), and what some statements take,
//! give and change (`lilac/flow`).
//!
//! What a function does to what it is given is the compiler's own summary
//! ([`lilac_hir::Effects`]), and what changes through another name are its
//! [`lilac_hir::ChangeSite`]s. In a program with errors it has neither: then only what is
//! written down counts, and a call that gets a `ref` is said to be able to change it.

use std::collections::BTreeMap;

use lilac_driver::Analysis;
use lilac_hir::intrinsics::Intrinsic;
use lilac_hir::{Changed, HirBlock, HirCallee, HirExpr, HirExprKind, HirStmt, LocalSite};
use lilac_resolve::{DefId, DefKind};
use lilac_span::hash::HashMap;
use lilac_span::{FileId, Span};
use lilac_tree::{NodeKind, Part};
use serde_json::{json, Value};

use super::{name_of, Asked, Target};
use crate::navigate;

/// What happens to a name where it stands.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Touch {
    /// Its value is looked at.
    pub is_read: bool,
    /// It, or a part of it, is something else afterwards.
    pub is_changed: bool,
    /// It is given to something that could change it, and nobody knows whether it does.
    pub is_lent: bool,
    /// The function that changes it, when it isn't an assignment.
    pub by: Option<DefId>,
}

/// What happens to each name in the bodies of `analysis`, by where it ends.
pub(super) fn touches(analysis: &Analysis) -> HashMap<(FileId, u32), Touch> {
    let mut walk = Walk {
        analysis,
        found: HashMap::default(),
    };
    for func in analysis.hir.funcs.iter().chain(&analysis.templates) {
        if let Some(body) = &func.body {
            walk.block(body);
        }
    }
    walk.found
}

#[derive(Clone, Copy)]
enum How {
    Changed(Option<DefId>),
    Lent(Option<DefId>),
}

struct Walk<'a> {
    analysis: &'a Analysis,
    found: HashMap<(FileId, u32), Touch>,
}

impl Walk<'_> {
    fn at(&mut self, span: Span) -> &mut Touch {
        self.found.entry((span.file, span.hi.0)).or_default()
    }

    /// The value `expr` and all in it: what is named there is read, what is assigned
    /// or given away to change is changed.
    fn expr(&mut self, expr: &HirExpr) {
        expr.walk(&mut |inner| match &inner.kind {
            HirExprKind::Local(_) | HirExprKind::Field { .. } | HirExprKind::Global(_) => {
                self.at(inner.span).is_read = true;
            }
            HirExprKind::Call { callee, args, .. } => self.call(callee, args),
            _ => {}
        });
    }

    fn call(&mut self, callee: &HirCallee, args: &[HirExpr]) {
        for (at, arg) in args.iter().enumerate() {
            if !arg.ty.is_ref || arg.ty.is_readonly {
                continue;
            }
            if let Some(how) = self.does(callee, at) {
                self.change(arg, how);
            }
        }
    }

    /// What `callee` does to what its argument `at`, a reference, points at.
    fn does(&self, callee: &HirCallee, at: usize) -> Option<How> {
        match callee {
            HirCallee::Func(key) => {
                let def = self.analysis.resolved.def(key.def);
                let (DefKind::Func(decl) | DefKind::Hook(decl)) = &def.kind else {
                    return Some(How::Lent(Some(key.def)));
                };
                let param = decl.params.get(at)?;
                let sig = self.analysis.sigs.get(&key.def);
                let ty = sig.and_then(|sig| sig.params.get(at));
                if ty.is_some_and(|ty| ty.is_readonly) {
                    return None;
                }
                match self.analysis.hir.effects.get(&key.def) {
                    // C's own code.
                    Some(_) if decl.body.is_none() => Some(How::Lent(Some(key.def))),
                    Some(effects) => {
                        let is_changed = effects.writes.contains(name_of(param));
                        is_changed.then_some(How::Changed(Some(key.def)))
                    }
                    None => Some(How::Lent(Some(key.def))),
                }
            }
            HirCallee::Value(_) | HirCallee::Assumed { .. } => Some(How::Lent(None)),
            HirCallee::Intrinsic(Intrinsic::Write | Intrinsic::Read | Intrinsic::Drop)
                if at == 0 =>
            {
                Some(How::Changed(None))
            }
            HirCallee::Intrinsic(_) => None,
        }
    }

    /// The place `expr` is changed: every name that leads to it is.
    fn change(&mut self, expr: &HirExpr, how: How) {
        match &expr.kind {
            HirExprKind::Local(_) | HirExprKind::Global(_) => self.mark(expr.span, how),
            HirExprKind::Field { base, .. } => {
                self.mark(expr.span, how);
                self.change(base, how);
            }
            HirExprKind::Deref(inner)
            | HirExprKind::RefOf(inner)
            | HirExprKind::Retype(inner)
            | HirExprKind::Then { value: inner, .. } => self.change(inner, how),
            // What a call hands back is in what it was given.
            HirExprKind::Call { callee, args, .. } => {
                let HirCallee::Func(key) = callee else { return };
                let def = self.analysis.resolved.def(key.def);
                let (DefKind::Func(decl) | DefKind::Hook(decl)) = &def.kind else {
                    return;
                };
                let effects = self.analysis.hir.effects.get(&key.def);
                for (param, arg) in decl.params.iter().zip(args) {
                    if let Some(effects) = effects {
                        if effects.hands_back.contains(name_of(param)) {
                            self.change(arg, how);
                        }
                    } else if arg.ty.is_ref && !arg.ty.is_readonly {
                        self.change(arg, How::Lent(Some(key.def)));
                    }
                }
            }
            _ => {}
        }
    }

    fn mark(&mut self, span: Span, how: How) {
        let touch = self.at(span);
        match how {
            How::Changed(by) => {
                touch.is_changed = true;
                touch.by = touch.by.or(by);
            }
            How::Lent(by) => {
                touch.is_lent = true;
                touch.by = touch.by.or(by);
            }
        }
    }

    fn block(&mut self, block: &HirBlock) {
        for stmt in &block.stmts {
            match stmt {
                HirStmt::Let { value, .. } | HirStmt::Expr(value) => self.expr(value),
                HirStmt::MultiLet { call, .. } => self.expr(call),
                HirStmt::Assign { place, value, .. } => {
                    self.expr(value);
                    // What leads to it is read, but not what is replaced as a whole.
                    if !matches!(place.kind, HirExprKind::Local(_) | HirExprKind::Global(_)) {
                        self.expr(place);
                    }
                    self.change(place, How::Changed(None));
                }
                HirStmt::If { cond, then, els } => {
                    self.expr(cond);
                    self.block(then);
                    self.block(els);
                }
                HirStmt::Loop(body) | HirStmt::Block(body) => self.block(body),
                HirStmt::Match {
                    scrutinee,
                    arms,
                    els,
                } => {
                    self.expr(scrutinee);
                    for arm in arms {
                        if arm.by_ref {
                            self.change(scrutinee, How::Lent(None));
                        }
                        self.block(&arm.body);
                    }
                    self.block(els);
                }
                HirStmt::Drop { .. }
                | HirStmt::Return(_)
                | HirStmt::Fail(_)
                | HirStmt::Break(_)
                | HirStmt::Continue(_)
                | HirStmt::Note(_) => {}
            }
        }
    }
}

/// What happens in some statements to a variable outside of them.
#[derive(Clone, Copy, Default)]
struct Flows {
    is_read: bool,
    is_changed: bool,
    is_lent: bool,
}

/// A variable outside of some statements that they use.
#[allow(clippy::struct_excessive_bools)] // Each can be, whatever the others are.
pub(crate) struct Taken {
    pub site: LocalSite,
    pub is_read: bool,
    pub is_changed: bool,
    pub is_lent: bool,
    pub is_used_after: bool,
}

/// What some statements take, give and do.
pub(crate) struct Flow {
    pub takes: Vec<Taken>,
    /// What they make that is used after them.
    pub gives: Vec<LocalSite>,
    pub exits: Exits,
    /// Whether something can come after them.
    pub goes_on: bool,
}

/// How some statements can leave.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // Each can be, whatever the others are.
pub(crate) struct Exits {
    pub returns: bool,
    pub fails: bool,
    pub breaks: bool,
    pub continues: bool,
}

impl Asked<'_> {
    /// Whether the check knew what each function changes.
    pub(crate) fn knows_changes(&self) -> bool {
        !self.analysis.hir.effects.is_empty()
    }

    pub(crate) fn touch(&self, span: Span) -> Touch {
        let found = self.index.touches.get(&(span.file, span.hi.0));
        found.copied().unwrap_or_default()
    }

    /// The changes to `of`, by where they are.
    fn changes_of(&self, of: Changed) -> impl Iterator<Item = Span> + '_ {
        let changes = self.analysis.hir.meaning.changes.iter();
        changes
            .filter(move |site| site.of == of)
            .map(|site| site.at)
    }

    /// Everywhere that what `node` names is used.
    pub(super) fn uses(&self, node: usize) -> Value {
        let (target, of) = match self.target(node) {
            Some(Target::Item(def)) => (navigate::Target::Item(def), Changed::Global(def)),
            Some(Target::Local(decl)) => (navigate::Target::Local(decl), Changed::Local(decl)),
            Some(Target::Builtin(_)) => {
                return json!({ "why": "It is part of the language" });
            }
            None => return json!({ "why": "It names nothing" }),
        };
        let mut spans = navigate::reference_spans(self.retained, target);
        let declared = match target {
            navigate::Target::Item(def) => Some(self.analysis.resolved.def(def).name_span),
            navigate::Target::Local(decl) | navigate::Target::Alias(decl) => Some(decl),
        };
        spans.sort_by_key(|span| super::place(*span));
        let mut rows = Vec::new();
        for span in &spans {
            let touch = self.touch(*span);
            let how = if Some(*span) == declared {
                "declared"
            } else if touch.is_changed {
                "changed"
            } else if touch.is_lent {
                "lent"
            } else {
                "read"
            };
            rows.push(self.use_row(*span, how, touch.by, false));
        }
        // Those that name something else: a reference to it.
        let is_shown = |at: Span| {
            spans.iter().any(|span| {
                let is_inside = span.file == at.file && at.lo <= span.lo && span.hi <= at.hi;
                is_inside && {
                    let touch = self.touch(*span);
                    touch.is_changed || touch.is_lent
                }
            })
        };
        for at in self.changes_of(of).filter(|at| !is_shown(*at)) {
            rows.push(self.use_row(at, "changed", None, true));
        }
        json!({ "uses": rows, "sure": self.knows_changes() })
    }

    fn use_row(&self, span: Span, how: &str, by: Option<DefId>, is_indirect: bool) -> Value {
        let mut row = json!({
            "how": how,
            "by": by.map(|def| self.declaration_row(Target::Item(def))),
            "indirect": is_indirect,
        });
        if let Some(place) = navigate::location(self.retained, span) {
            row["uri"] = json!(place.uri);
            row["range"] = json!(place.range);
        }
        if span.file == self.file {
            let node = self.smallest(span);
            row["node"] = json!(self.view.ids[node]);
        }
        row
    }

    /// The smallest node around `span`.
    fn smallest(&self, span: Span) -> usize {
        let (start, end) = (span.lo.0 as usize, span.hi.0 as usize);
        let mut node = 0;
        while let Some(inner) = self.tree().children(node).find(|child| {
            let (first, last) = self.tree().place(*child);
            first <= start && end <= last
        }) {
            node = inner;
        }
        node
    }

    // ---- lilac/flow ----

    /// The reply to `lilac/flow`.
    pub(super) fn flow(&self, first: usize, last: usize) -> Value {
        let flow = match self.flow_of(first, last) {
            Ok(flow) => flow,
            Err(why) => return json!({ "why": why }),
        };
        let row = |site: &LocalSite| {
            json!({
                "name": self.source(site.decl),
                "type": self.type_row(site.ty),
                "declaration": self.declaration_row(Target::Local(site.decl)),
            })
        };
        let takes = flow.takes.iter().map(|taken| {
            let mut row = row(&taken.site);
            row["read"] = json!(taken.is_read);
            row["changed"] = json!(taken.is_changed);
            row["lent"] = json!(taken.is_lent && !taken.is_changed);
            row["after"] = json!(taken.is_used_after);
            row
        });
        json!({
            "takes": takes.collect::<Vec<_>>(),
            "gives": flow.gives.iter().map(row).collect::<Vec<_>>(),
            "returns": flow.exits.returns,
            "fails": flow.exits.fails,
            "breaks": flow.exits.breaks,
            "continues": flow.exits.continues,
            "goesOn": flow.goes_on,
            "sure": self.knows_changes(),
        })
    }

    /// What the statements from `first` to `last` take from around them, what they give,
    /// and how they leave.
    pub(crate) fn flow_of(&self, first: usize, last: usize) -> Result<Flow, String> {
        let around = self.parent(first);
        let is_block = matches!(self.kind(around), NodeKind::Block);
        if !is_block || self.parent(last) != around || last < first {
            return Err("These aren't statements one after the other".to_owned());
        }
        let region = Span::new(self.span(first).lo.0, self.span(last).hi.0, self.file);
        let is_in =
            |span: Span| span.file == region.file && region.lo <= span.lo && span.hi <= region.hi;

        let mut outside: BTreeMap<u32, (LocalSite, Flows)> = BTreeMap::new();
        let mut made: BTreeMap<u32, LocalSite> = BTreeMap::new();
        for site in &self.retained.index.locals {
            if site.span.file != self.file {
                continue;
            }
            let is_declared_in = is_in(site.decl);
            if is_declared_in && site.span.lo >= region.hi {
                made.entry(site.decl.lo.0).or_insert(*site);
            } else if !is_declared_in && is_in(site.span) {
                let touch = self.touch(site.span);
                let (_, flows) = outside
                    .entry(site.decl.lo.0)
                    .or_insert_with(|| (*site, Flows::default()));
                flows.is_read |= touch.is_read || !(touch.is_changed || touch.is_lent);
                flows.is_changed |= touch.is_changed;
                flows.is_lent |= touch.is_lent;
            }
        }
        // What changes through another name is changed too.
        for site in &self.analysis.hir.meaning.changes {
            let Changed::Local(decl) = site.of else {
                continue;
            };
            if !is_in(site.at) || is_in(decl) || decl.file != self.file {
                continue;
            }
            if let Some(local) = self.local_site(decl) {
                let (_, flows) = outside
                    .entry(decl.lo.0)
                    .or_insert_with(|| (*local, Flows::default()));
                flows.is_changed = true;
            }
        }

        let takes = outside.values().map(|(site, flows)| Taken {
            site: *site,
            is_read: flows.is_read,
            is_changed: flows.is_changed,
            is_lent: flows.is_lent,
            is_used_after: self.is_used_after(site, first, region),
        });
        let mut exits = Exits::default();
        self.find_exits(first, last, &mut exits);
        Ok(Flow {
            takes: takes.collect(),
            gives: made.values().copied().collect(),
            exits,
            goes_on: !self.always_leaves(last),
        })
    }

    /// Whether somebody may look at the variable of `site` once the region is done: behind
    /// it, in the next round of a loop around it, or after the function.
    fn is_used_after(&self, site: &LocalSite, first: usize, region: Span) -> bool {
        let is_seen_outside = site.kind == lilac_hir::LocalKind::Signature
            || self.is_out(site.decl)
            || site.ty.is_ref && !site.ty.is_readonly;
        if is_seen_outside {
            return true;
        }
        let mut around = self.parent(first);
        let mut from = region.hi;
        while around != 0 {
            let span = self.span(around);
            if span.lo <= site.decl.lo {
                break;
            }
            if self.kind(around) == NodeKind::Loop {
                from = span.lo;
            }
            around = self.parent(around);
        }
        let all = self.retained.index.locals.iter();
        let mut uses = all.filter(|other| other.decl == site.decl && other.span != site.decl);
        uses.any(|other| {
            let is_in = region.lo <= other.span.lo && other.span.hi <= region.hi;
            other.span.lo >= from && (!is_in || from < region.lo)
        })
    }

    /// Whether the variable declared at `decl` is what its function gives.
    fn is_out(&self, decl: Span) -> bool {
        let node = self.smallest(decl);
        let slot = if self.part(node) == Part::Name {
            self.parent(node)
        } else {
            node
        };
        matches!(self.part(slot), Part::Out | Part::Failure)
    }

    fn find_exits(&self, first: usize, last: usize, exits: &mut Exits) {
        let end = self.tree().nodes[last].next as usize;
        let mut node = first;
        while node < end {
            match self.kind(node) {
                // It leaves itself, and nothing around it.
                NodeKind::Closure => {
                    node = self.tree().nodes[node].next as usize;
                    continue;
                }
                NodeKind::Return => exits.returns = true,
                NodeKind::Fail => exits.fails = true,
                kind @ (NodeKind::Break | NodeKind::Continue) => {
                    let mut around = self.parent(node);
                    let mut is_inside = false;
                    while around >= first {
                        is_inside |= self.kind(around) == NodeKind::Loop;
                        around = self.parent(around);
                    }
                    if !is_inside {
                        exits.breaks |= kind == NodeKind::Break;
                        exits.continues |= kind == NodeKind::Continue;
                    }
                }
                _ => {}
            }
            node += 1;
        }
    }

    /// Whether nothing comes after the statement `node`.
    fn always_leaves(&self, node: usize) -> bool {
        match self.kind(node) {
            NodeKind::Return | NodeKind::Fail | NodeKind::Break | NodeKind::Continue => true,
            NodeKind::Call => match self.target(node) {
                Some(Target::Item(def)) => {
                    matches!(&self.analysis.resolved.def(def).kind, DefKind::Func(decl) if decl.never)
                }
                Some(Target::Builtin(intrinsic)) => {
                    matches!(intrinsic, Intrinsic::Panic | Intrinsic::Trap)
                }
                _ => false,
            },
            NodeKind::If => {
                let other = self.child(node, Part::Else);
                let body = self.child(node, Part::Body);
                let both = [body, other];
                both.iter()
                    .all(|part| part.is_some_and(|part| self.always_leaves(part)))
            }
            NodeKind::Block => {
                let last = self.tree().children(node).last();
                last.is_some_and(|last| self.always_leaves(last))
            }
            _ => false,
        }
    }
}
