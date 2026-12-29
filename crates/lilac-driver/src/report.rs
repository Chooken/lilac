//! What `lilac report` finds in a program that compiles (`docs/roadmap-done.md`
//! 21.5): places worth a look now and then, none of them a mistake. It reads the
//! checked bodies, so it says what the compiler does and changes nothing.

use std::collections::BTreeMap;

use lilac_ast::Type as AstType;
use lilac_hir::{
    FuncKey, HirBlock, HirCallee, HirExpr, HirExprKind, HirFunc, HirOld, HirProgram, HirStmt,
    Intrinsic, LocalId,
};
use lilac_resolve::{DefKind, Resolved};
use lilac_span::hash::HashMap;
use lilac_span::{FileId, Span};
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef, Types};

use crate::{Analysis, Session};

/// What a report looks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Report {
    /// `match` statements that leave variants out with no `else`.
    Matches,
    /// Where safety rests on who wrote the code.
    Unsafe,
    /// Copies that run a hook, and moves nobody wrote.
    Copies,
}

/// One place a report found.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Finding {
    /// Where it is.
    pub span: Span,
    /// The function it is in, as in source.
    pub function: Option<String>,
    /// What is there, in words.
    pub text: String,
    /// Short ownership label for an editor. Other reports have none.
    pub ownership: Option<&'static str>,
    /// Whether it is in the project, not in a library.
    pub is_own: bool,
}

/// How many types one place of a generic body lists.
const SHOWN_TYPES: usize = 3;

impl Session {
    /// What `report` finds in the last compile, whose analysis was kept
    /// ([`crate::Config::keep_analysis`]), in source order. A place in a generic
    /// body is listed once.
    #[must_use]
    pub fn findings(&self, report: Report) -> Vec<Finding> {
        let Some(analysis) = &self.output.analysis else {
            return Vec::new();
        };
        let mut finder = Finder::new(analysis);
        match report {
            Report::Matches => finder.matches(),
            Report::Unsafe => finder.unsafe_places(),
            Report::Copies => finder.copies(),
        }

        let found = finder.found.into_iter();
        found
            .map(|((file, lo, hi, what), place)| {
                let file = FileId(file);
                let span = Span::new(lo, hi, file);
                Finding {
                    span,
                    function: place.function,
                    text: with_types(what, &place.types),
                    ownership: match what {
                        COPIES => Some("copy"),
                        MOVES => Some("move"),
                        MAY_COPY => Some("may copy"),
                        _ => None,
                    },
                    is_own: self.is_own_file(file),
                }
            })
            .collect()
    }
}

/// `what`, with the types it is about.
fn with_types(what: &str, types: &[String]) -> String {
    if types.is_empty() {
        return what.to_owned();
    }
    let shown = types.iter().take(SHOWN_TYPES);
    let mut shown: Vec<String> = shown.map(|ty| format!("`{ty}`")).collect();
    if types.len() > SHOWN_TYPES {
        shown.push(format!("{} more", types.len() - SHOWN_TYPES));
    }
    format!("{what} {}", shown.join(", "))
}

/// The place's file, start and end, and what is there.
type Key = (u32, u32, u32, &'static str);

/// What is known of one place.
#[derive(Default)]
struct Place {
    function: Option<String>,
    /// What it is about: types, or names. More than one in a generic body.
    types: Vec<String>,
}

struct Finder<'a> {
    analysis: &'a Analysis,
    resolved: &'a Resolved,
    types: &'a Types,
    hir: &'a HirProgram,
    /// By type, whether copying one runs a hook.
    copies: HashMap<TypeId, bool>,
    found: BTreeMap<Key, Place>,
}

impl<'a> Finder<'a> {
    fn new(analysis: &'a Analysis) -> Self {
        Self {
            analysis,
            resolved: &analysis.resolved,
            types: &analysis.types,
            hir: &analysis.hir,
            copies: HashMap::default(),
            found: BTreeMap::new(),
        }
    }

    fn add(&mut self, span: Span, function: Option<&FuncKey>, what: &'static str, about: String) {
        // What the compiler wrote is in no file.
        if span.is_dummy() {
            return;
        }
        let key = (span.file.0, span.lo.0, span.hi.0, what);
        let place = self.found.entry(key).or_default();
        if place.function.is_none() {
            place.function = function.map(|key| self.resolved.qualified_name(key.def));
        }
        if !about.is_empty() && !place.types.contains(&about) {
            place.types.push(about);
        }
    }

    /// Every function that checked, generic ones nothing uses among them.
    fn funcs(&self) -> impl Iterator<Item = &'a HirFunc> {
        self.hir.funcs.iter().chain(&self.analysis.templates)
    }

    fn matches(&mut self) {
        for site in &self.hir.matches {
            let names: Vec<String> = site.missing.iter().map(|name| format!(".{name}")).collect();
            let start = Span::new(site.span.lo.0, site.span.lo.0, site.span.file);
            for name in names {
                self.add(start, None, "a `match` does nothing for", name);
            }
        }
    }

    // ---- unsafe --------------------------------------------------------

    fn unsafe_places(&mut self) {
        self.stored_references();
        for func in self.funcs() {
            let Some(body) = &func.body else { continue };
            // The cast inside one already listed, and the address of a `@write`.
            let mut listed: Option<Span> = None;
            body.walk_exprs(&mut |expr| self.unsafe_expr(&func.key, expr, &mut listed));
        }
    }

    /// Each `unsafe ref` that a declaration stores.
    fn stored_references(&mut self) {
        for id in self.resolved.ids() {
            let def = self.resolved.def(id);
            let ty: Option<&AstType> = match &def.kind {
                DefKind::Field(ty) | DefKind::Global { ty, .. } => Some(ty),
                DefKind::Variant { payload, .. } => payload.as_ref(),
                _ => None,
            };
            if ty.is_some_and(|ty| ty.is_unsafe) {
                let name = self.resolved.qualified_name(id);
                self.add(def.name_span, None, "stores an `unsafe ref`:", name);
            }
        }
    }

    fn unsafe_expr(&mut self, func: &FuncKey, expr: &HirExpr, listed: &mut Option<Span>) {
        let is_listed = listed.take() == Some(expr.span);
        match &expr.kind {
            HirExprKind::Call { callee, .. } => self.unsafe_call(func, expr, callee, listed),
            HirExprKind::Retype(from) => {
                let unknown = Builtin::Unknown.id();
                if is_listed || (from.ty.id != unknown && expr.ty.id != unknown) {
                    return;
                }
                let what = if from.ty.id == unknown || is_erasing(from) {
                    *listed = Some(from.span);
                    "casts, unchecked, to"
                } else {
                    "hands an address out as"
                };
                self.add(expr.span, Some(func), what, self.types.display_ref(expr.ty));
            }
            _ => {}
        }
    }

    fn unsafe_call(
        &mut self,
        func: &FuncKey,
        call: &HirExpr,
        callee: &HirCallee,
        listed: &mut Option<Span>,
    ) {
        match callee {
            HirCallee::Intrinsic(intrinsic) => {
                let Some(name) = raw_memory(*intrinsic) else {
                    return;
                };
                if *intrinsic == Intrinsic::Write {
                    *listed = Some(call.span);
                }
                self.add(call.span, Some(func), "raw memory:", name.to_owned());
            }
            HirCallee::Func(key) => {
                let decl = self.resolved.def(key.def).func();
                if decl.is_some_and(|decl| decl.is_extern) {
                    let name = self.resolved.qualified_name(key.def);
                    self.add(call.span, Some(func), "calls outside Lilac:", name);
                }
            }
            HirCallee::Value(value) => {
                let kind = self.types.kind(value.ty.id);
                if matches!(kind, TypeKind::Func { c_abi: true, .. }) {
                    let ty = self.types.display_ref(value.ty);
                    self.add(call.span, Some(func), "calls outside Lilac, through a", ty);
                }
            }
            HirCallee::Assumed { .. } => {}
        }
    }

    // ---- copies --------------------------------------------------------

    fn copies(&mut self) {
        for func in &self.hir.funcs {
            if let Some(body) = &func.body {
                Values { finder: self, func }.block(body);
            }
        }
    }

    /// Whether copying a `ty` runs an `@on_copy`, its own or a part's: lowering's
    /// rule.
    fn needs_copy(&mut self, ty: TypeRef) -> bool {
        if ty.is_ref {
            return false;
        }
        if let Some(known) = self.copies.get(&ty.id) {
            return *known;
        }

        self.copies.insert(ty.id, false);
        let elem = match self.types.kind(ty.id) {
            TypeKind::Array { elem, .. } => Some(TypeRef::value(*elem)),
            _ => None,
        };
        let hooks = self.hir.hooks.get(&ty.id);
        let slots = self.hir.layouts.get(&ty.id).map(lilac_hir::Layout::slots);
        let copies = hooks.is_some_and(|hooks| hooks.copy.is_some())
            || slots
                .into_iter()
                .flatten()
                .any(|(_, ty)| self.needs_copy(ty))
            || elem.is_some_and(|elem| self.needs_copy(elem));
        self.copies.insert(ty.id, copies);
        copies
    }
}

/// Whether `expr` casts to `ref unknown`.
fn is_erasing(expr: &HirExpr) -> bool {
    matches!(expr.kind, HirExprKind::Retype(_)) && expr.ty.id == Builtin::Unknown.id()
}

/// The name of an operation that reads or writes wherever it is told to.
fn raw_memory(intrinsic: Intrinsic) -> Option<&'static str> {
    Some(match intrinsic {
        Intrinsic::LoadU8 => "@load_u8",
        Intrinsic::StoreU8 => "@store_u8",
        Intrinsic::Memcpy => "@memcpy",
        Intrinsic::Memmove => "@memmove",
        Intrinsic::Memset => "@memset",
        Intrinsic::PtrAdd => "@ptr_add",
        Intrinsic::AddressToPtr => "@address_to_ptr",
        Intrinsic::ByteBufferFrom => "@byte_buffer_from",
        Intrinsic::VectorLoad => "@vector_load",
        Intrinsic::VectorStore => "@vector_store",
        Intrinsic::Write => "@write",
        Intrinsic::Read => "@read",
        Intrinsic::Drop => "@drop",
        Intrinsic::Uninitialized => "@uninitialized",
        _ => return None,
    })
}

const COPIES: &str = "copies, with its hook, a";
/// Where the value may be part of what it is added to, which shows as it runs.
const MAY_COPY: &str = "may copy, with its hook, a";
const MOVES: &str = "moves a";

/// Walks a body the way lowering reads it: a place that becomes someone's value
/// is copied, one that is only looked at is not.
struct Values<'f, 'a> {
    finder: &'f mut Finder<'a>,
    func: &'a HirFunc,
}

impl Values<'_, '_> {
    fn block(&mut self, block: &HirBlock) {
        for stmt in &block.stmts {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &HirStmt) {
        match stmt {
            HirStmt::Let { value, .. } => self.value(value),
            HirStmt::MultiLet { call, .. } => self.look(call),
            HirStmt::Assign { place, value, old } => {
                self.look(place);
                self.assigned(value, old);
            }
            HirStmt::Expr(expr) => self.look(expr),
            HirStmt::If { cond, then, els } => {
                self.look(cond);
                self.block(then);
                self.block(els);
            }
            HirStmt::Loop(body) | HirStmt::Block(body) => self.block(body),
            HirStmt::Match {
                scrutinee,
                arms,
                els,
            } => {
                self.look(scrutinee);
                for arm in arms {
                    self.capture(arm.capture, arm.moves, arm.by_ref);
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

    /// The value of an assignment. In `x += y` the operator may take `x` as it is.
    fn assigned(&mut self, value: &HirExpr, old: &HirOld) {
        match (&value.kind, old) {
            (HirExprKind::Call { args, .. }, HirOld::Taken { may_overlap }) => {
                let left = args.first().filter(|_| *may_overlap);
                if let Some(left) = left.filter(|left| self.finder.needs_copy(left.ty)) {
                    self.note(MAY_COPY, value.span, left.ty);
                }
                for arg in args.iter().skip(1) {
                    self.value(arg);
                }
            }
            _ => self.value(value),
        }
    }

    /// `expr` gets a new owner.
    fn value(&mut self, expr: &HirExpr) {
        // What runs between is the compiler's own.
        if let HirExprKind::Then { value, .. } = &expr.kind {
            self.value(value);
            return;
        }
        if expr.is_place() && self.finder.needs_copy(expr.ty) {
            self.note(COPIES, expr.span, expr.ty);
        }
        self.look(expr);
    }

    /// `expr` is read where it is.
    fn look(&mut self, expr: &HirExpr) {
        match &expr.kind {
            HirExprKind::Move(place) => {
                // `@move(a)` is wider than `a`.
                if place.span == expr.span && self.is_named(place) {
                    self.note(MOVES, expr.span, expr.ty);
                }
                self.look(place);
            }
            HirExprKind::Struct(values) => {
                for value in values {
                    self.value(value);
                }
            }
            HirExprKind::Variant { payload, .. } => {
                if let Some(payload) = payload {
                    self.value(payload);
                }
            }
            // It ends the value where it is.
            HirExprKind::Call {
                callee: HirCallee::Intrinsic(Intrinsic::Discard),
                ..
            } => {}
            HirExprKind::Call { callee, args, .. } => {
                if let HirCallee::Value(callee) = callee {
                    self.look(callee);
                }
                for arg in args {
                    self.value(arg);
                }
            }
            HirExprKind::If { cond, then, els } => {
                self.look(cond);
                self.value(then);
                self.value(els);
            }
            HirExprKind::Bind { value, body, .. } => {
                self.value(value);
                self.value(body);
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => {
                self.look(scrutinee);
                for arm in arms {
                    self.capture(arm.capture, arm.moves, arm.by_ref);
                    self.value(&arm.value);
                }
                self.value(els);
            }
            _ => expr.parts(&mut |part| self.look(part)),
        }
    }

    /// A payload that an arm takes as `capture`.
    fn capture(&mut self, capture: Option<LocalId>, moves: bool, by_ref: bool) {
        let Some(local) = capture.map(|capture| self.func.local(capture)) else {
            return;
        };
        let (span, ty) = (local.span, local.ty);
        if moves {
            self.note(MOVES, span, ty);
        } else if !by_ref && self.finder.needs_copy(ty) {
            self.note(COPIES, span, ty);
        }
    }

    /// Whether `place` is part of a variable that has a name in the source.
    fn is_named(&self, place: &HirExpr) -> bool {
        match &place.kind {
            HirExprKind::Local(local) => !self.func.local(*local).name.is_empty(),
            HirExprKind::Field { base, .. } => self.is_named(base),
            _ => true,
        }
    }

    fn note(&mut self, what: &'static str, span: Span, ty: TypeRef) {
        let shown = self.finder.types.display_ref(ty);
        self.finder.add(span, Some(&self.func.key), what, shown);
    }
}
