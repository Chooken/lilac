//! Which functions a function value may be: every one whose reference
//! flows there, through locals, parameters, outs, fields, payloads and
//! globals. A field is one place for every value of its type. A table read
//! as another structure (`ref table as ref unknown as ref Erased`) hands
//! its fields on in order. A value nothing is seen to flow to (one read
//! from memory) may be any function taken with its type.

use std::collections::BTreeSet;

use lilac_hir::{
    FuncKey, HirBlock, HirCallee, HirExpr, HirExprKind, HirFunc, HirPattern, HirStmt, Layout,
    LocalId,
};
use lilac_resolve::DefId;
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::parallel;
use lilac_ty::{TypeId, TypeRef};

use super::walk::branch;
use crate::Checker;

/// Somewhere a function value is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Node {
    /// A local of the function with this index.
    Local(usize, LocalId),
    Field(TypeId, u32),
    Payload(TypeId, u32),
    Global(DefId),
}

/// The functions known to be at each node.
#[derive(Debug, Default)]
pub(super) struct Values {
    known: HashMap<Node, BTreeSet<usize>>,
    into: HashMap<Node, HashSet<Node>>,
    /// Every function whose address is taken, by the type it is taken as.
    taken: HashMap<TypeId, BTreeSet<usize>>,
}

/// Where a value comes from.
enum From {
    Func(usize),
    Node(Node),
}

/// A call through a function value: the function it is in, the value and
/// the arguments.
type Site<'h> = (usize, &'h HirExpr, &'h [HirExpr]);

/// The function a constant or a global's initializer is in: none.
const NOWHERE: usize = usize::MAX;

/// How functions are found.
#[derive(Clone, Copy)]
pub(super) struct Lookup<'c, 'a> {
    pub c: &'c Checker<'a>,
    pub funcs: &'c [HirFunc],
    pub index: &'c HashMap<&'c FuncKey, usize>,
}

/// What one run of functions says: which values flow where, and the calls through
/// one. It is put together with the others' in order.
struct Builder<'c, 'a> {
    of: Lookup<'c, 'a>,
    flows: Vec<(From, Node)>,
    sites: Vec<Site<'c>>,
}

impl Values {
    pub(super) fn of<'c>(
        c: &'c Checker<'_>,
        funcs: &'c [HirFunc],
        index: &HashMap<&'c FuncKey, usize>,
    ) -> Self {
        let of = Lookup { c, funcs, index };
        let mut values = Values::default();
        for (key, ty) in c.functions_taken(funcs) {
            if let Some(func) = index.get(&key) {
                values.taken.entry(ty).or_default().insert(*func);
            }
        }

        let runs = parallel::batches(
            funcs.len(),
            || (),
            |(), batch| {
                let mut builder = Builder::new(of);
                for at in batch {
                    if let Some(body) = &funcs[at].body {
                        builder.block(at, body);
                    }
                }
                (builder.flows, builder.sites)
            },
        );
        let mut builder = Builder::new(of);
        for (flows, sites) in runs {
            values.take(flows);
            builder.sites.extend(sites);
        }
        for value in c.out.consts.values() {
            builder.expr(NOWHERE, value);
        }
        for (def, global) in &c.out.globals {
            if let Some(value) = &global.value {
                builder.expr(NOWHERE, value);
                builder.connect(NOWHERE, value, 0, Node::Global(*def));
            }
        }
        values.take(std::mem::take(&mut builder.flows));
        builder.call_values(&mut values);
        values
    }

    fn take(&mut self, flows: Vec<(From, Node)>) {
        for (from, to) in flows {
            match from {
                From::Func(func) => self.add(to, func),
                From::Node(from) => self.join(from, to),
            }
        }
    }

    fn add(&mut self, node: Node, func: usize) {
        let mut stack = vec![node];
        while let Some(node) = stack.pop() {
            if self.known.entry(node).or_default().insert(func) {
                stack.extend(self.into.get(&node).into_iter().flatten());
            }
        }
    }

    fn join(&mut self, from: Node, to: Node) {
        if from != to && self.into.entry(from).or_default().insert(to) {
            for func in self.known.get(&from).cloned().unwrap_or_default() {
                self.add(to, func);
            }
        }
    }

    /// The functions the value `expr`, in function `at`, may be.
    pub(super) fn functions(&self, of: Lookup, at: usize, expr: &HirExpr) -> BTreeSet<usize> {
        let found = self.seen(of, at, expr);
        if !found.is_empty() {
            return found;
        }
        let mut value = expr;
        while let HirExprKind::Retype(inner) = &value.kind {
            value = inner;
        }
        self.taken.get(&value.ty.id).cloned().unwrap_or_default()
    }

    /// Those seen to flow there.
    fn seen(&self, of: Lookup, at: usize, expr: &HirExpr) -> BTreeSet<usize> {
        let mut found = BTreeSet::new();
        for from in sources(of, at, expr, 0) {
            match from {
                From::Func(func) => {
                    found.insert(func);
                }
                From::Node(node) => {
                    found.extend(self.known.get(&node).into_iter().flatten().copied());
                }
            }
        }
        found
    }
}

/// Where out `out` of `expr`, in function `at`, comes from.
fn sources(of: Lookup, at: usize, expr: &HirExpr, out: usize) -> Vec<From> {
    let mut found = Vec::new();
    let mut stack = vec![(expr, out)];
    while let Some((expr, out)) = stack.pop() {
        match &expr.kind {
            HirExprKind::FuncRef(key) => {
                found.extend(of.index.get(key).copied().map(From::Func));
            }
            HirExprKind::Local(local) => found.push(From::Node(Node::Local(at, *local))),
            HirExprKind::Field { base, index } => {
                found.push(From::Node(Node::Field(base.ty.id, *index)));
            }
            HirExprKind::Global(def) => found.push(From::Node(Node::Global(*def))),
            HirExprKind::Const(def) => {
                stack.extend(of.c.out.consts.get(def).map(|value| (value, 0)));
            }
            HirExprKind::Retype(inner)
            | HirExprKind::Move(inner)
            | HirExprKind::Deref(inner)
            | HirExprKind::RefOf(inner)
            | HirExprKind::Then { value: inner, .. } => stack.push((inner, out)),
            HirExprKind::Call {
                callee: HirCallee::Func(key),
                ..
            } => {
                if let Some(func) = of.index.get(key) {
                    let local = of.funcs[*func].returns.get(out);
                    found.extend(local.map(|local| From::Node(Node::Local(*func, *local))));
                }
            }
            HirExprKind::If { then, els, .. } => {
                stack.push((then, out));
                stack.push((els, out));
            }
            HirExprKind::Match { arms, els, .. } => {
                stack.extend(arms.iter().map(|arm| (&arm.value, out)));
                stack.push((els, out));
            }
            HirExprKind::Bind { body, .. } => stack.push((body, out)),
            _ => {}
        }
    }
    found
}

/// Whether each side of an `if` on `cond` may run: a constant rules one out.
fn arms(cond: &HirExpr) -> (bool, bool) {
    match branch(cond) {
        Some((taken, _)) => (taken, !taken),
        None => (true, true),
    }
}

impl<'c, 'a> Builder<'c, 'a> {
    fn new(of: Lookup<'c, 'a>) -> Self {
        Self {
            of,
            flows: Vec::new(),
            sites: Vec::new(),
        }
    }

    fn is_value(&self, ty: TypeRef) -> bool {
        ty.is_ref && self.of.c.types.is_func(ty.id)
    }

    /// Nothing says what type a local in a constant has, so it is taken for one.
    fn local_is_value(&self, at: usize, local: LocalId) -> bool {
        at == NOWHERE || self.is_value(self.of.funcs[at].locals[local.0 as usize].ty)
    }

    /// Out `out` of `expr` flows to `node`.
    fn connect(&mut self, at: usize, expr: &HirExpr, out: usize, node: Node) {
        let sources = sources(self.of, at, expr, out);
        self.flows
            .extend(sources.into_iter().map(|from| (from, node)));
    }

    fn bind(&mut self, at: usize, locals: &[LocalId], value: &HirExpr) {
        for (out, local) in locals.iter().enumerate() {
            if self.local_is_value(at, *local) {
                self.connect(at, value, out, Node::Local(at, *local));
            }
        }
    }

    fn capture(
        &mut self,
        at: usize,
        scrutinee: &HirExpr,
        pattern: &'c HirPattern,
        capture: Option<LocalId>,
    ) {
        if let HirPattern::Eql { test, .. } = pattern {
            self.expr(at, test);
        }
        if let (HirPattern::Variant(index), Some(capture)) = (pattern, capture) {
            if self.local_is_value(at, capture) {
                let from = Node::Payload(scrutinee.ty.id, *index);
                self.flows
                    .push((From::Node(from), Node::Local(at, capture)));
            }
        }
    }

    fn assign(&mut self, at: usize, place: &'c HirExpr, value: &'c HirExpr) {
        self.expr(at, place);
        self.expr(at, value);
        if !self.is_value(value.ty) {
            return;
        }
        let node = match &place.kind {
            HirExprKind::Local(local) => Node::Local(at, *local),
            HirExprKind::Field { base, index } => Node::Field(base.ty.id, *index),
            HirExprKind::Global(def) => Node::Global(*def),
            _ => return,
        };
        self.connect(at, value, 0, node);
    }

    fn block(&mut self, at: usize, block: &'c HirBlock) {
        for stmt in &block.stmts {
            match stmt {
                HirStmt::Let { local, value } => {
                    self.expr(at, value);
                    self.bind(at, &[*local], value);
                }
                HirStmt::MultiLet { locals, call } => {
                    self.expr(at, call);
                    self.bind(at, locals, call);
                }
                HirStmt::Assign { place, value, .. } => self.assign(at, place, value),
                HirStmt::Expr(value) | HirStmt::Note(value) => self.expr(at, value),
                HirStmt::If { cond, then, els } => {
                    self.expr(at, cond);
                    let (then_runs, else_runs) = arms(cond);
                    if then_runs {
                        self.block(at, then);
                    }
                    if else_runs {
                        self.block(at, els);
                    }
                }
                HirStmt::Loop(body) | HirStmt::Block(body) => self.block(at, body),
                HirStmt::Match {
                    scrutinee,
                    arms,
                    els,
                } => {
                    self.expr(at, scrutinee);
                    for arm in arms {
                        self.capture(at, scrutinee, &arm.pattern, arm.capture);
                        self.block(at, &arm.body);
                    }
                    self.block(at, els);
                }
                HirStmt::Drop { .. }
                | HirStmt::Return(_)
                | HirStmt::Fail(_)
                | HirStmt::Break(_)
                | HirStmt::Continue(_) => {}
            }
        }
    }

    fn expr(&mut self, at: usize, expr: &'c HirExpr) {
        match &expr.kind {
            HirExprKind::Struct(values) => {
                for (field, value) in (0..).zip(values) {
                    if self.is_value(value.ty) {
                        self.connect(at, value, 0, Node::Field(expr.ty.id, field));
                    }
                    self.expr(at, value);
                }
            }
            HirExprKind::Variant {
                index,
                payload: Some(payload),
            } => {
                if self.is_value(payload.ty) {
                    self.connect(at, payload, 0, Node::Payload(expr.ty.id, *index));
                }
                self.expr(at, payload);
            }
            HirExprKind::Call { callee, args, .. } => {
                match callee {
                    HirCallee::Func(key) => {
                        if let Some(func) = self.of.index.get(key) {
                            self.arguments(at, *func, args);
                        }
                    }
                    HirCallee::Value(value) => {
                        self.sites.push((at, value, args));
                        self.expr(at, value);
                    }
                    HirCallee::Intrinsic(_) | HirCallee::Assumed { .. } => {}
                }
                for arg in args {
                    self.expr(at, arg);
                }
            }
            HirExprKind::Bind {
                locals,
                value,
                body,
                ..
            } => {
                self.expr(at, value);
                self.bind(at, locals, value);
                self.expr(at, body);
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => {
                self.expr(at, scrutinee);
                for arm in arms {
                    self.capture(at, scrutinee, &arm.pattern, arm.capture);
                    self.expr(at, &arm.value);
                }
                self.expr(at, els);
            }
            HirExprKind::Retype(inner) => {
                self.erase(expr, inner);
                self.expr(at, inner);
            }
            HirExprKind::Field { base, .. }
            | HirExprKind::Deref(base)
            | HirExprKind::Move(base)
            | HirExprKind::RefOf(base)
            | HirExprKind::Not(base)
            | HirExprKind::Never(base)
            | HirExprKind::Tag(base)
            | HirExprKind::FromTag(base)
            | HirExprKind::IsTag { number: base, .. }
            | HirExprKind::Then { value: base, .. } => self.expr(at, base),
            HirExprKind::Format(format) => {
                for hole in &format.holes {
                    self.expr(at, &hole.value);
                }
            }
            HirExprKind::Eq(lhs, rhs)
            | HirExprKind::PartsEq(lhs, rhs)
            | HirExprKind::Logic { lhs, rhs, .. } => {
                self.expr(at, lhs);
                self.expr(at, rhs);
            }
            HirExprKind::If { cond, then, els } => {
                self.expr(at, cond);
                let (then_runs, else_runs) = arms(cond);
                if then_runs {
                    self.expr(at, then);
                }
                if else_runs {
                    self.expr(at, els);
                }
            }
            _ => {}
        }
    }

    /// The structure `inner` points at is read as the one `expr` does.
    fn erase(&mut self, expr: &HirExpr, inner: &HirExpr) {
        let mut from = inner;
        while let HirExprKind::Retype(inner) = &from.kind {
            from = inner;
        }
        if from.ty.id == expr.ty.id {
            return;
        }
        let layouts = &self.of.c.out.layouts;
        let (Some(Layout::Object { fields: old }), Some(Layout::Object { fields: new })) =
            (layouts.get(&from.ty.id), layouts.get(&expr.ty.id))
        else {
            return;
        };
        for (field, ((_, old), (_, new))) in (0..).zip(old.iter().zip(new)) {
            if self.is_value(*old) && self.is_value(*new) {
                let from = Node::Field(from.ty.id, field);
                self.flows
                    .push((From::Node(from), Node::Field(expr.ty.id, field)));
            }
        }
    }

    fn arguments(&mut self, at: usize, func: usize, args: &[HirExpr]) {
        for (param, arg) in self.of.funcs[func].params.iter().zip(args) {
            if self.is_value(arg.ty) {
                self.connect(at, arg, 0, Node::Local(func, *param));
            }
        }
    }

    /// What is given to a call through a value goes to each function it may
    /// be, which may make other calls reach more.
    fn call_values(&mut self, values: &mut Values) {
        let sites = std::mem::take(&mut self.sites);
        let mut done = vec![BTreeSet::new(); sites.len()];
        loop {
            let mut grew = false;
            for ((at, value, args), done) in sites.iter().zip(&mut done) {
                for target in values.seen(self.of, *at, value) {
                    if done.insert(target) {
                        grew = true;
                        self.arguments(*at, target, args);
                        values.take(std::mem::take(&mut self.flows));
                    }
                }
            }
            if !grew {
                return;
            }
        }
    }
}
