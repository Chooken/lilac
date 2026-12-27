//! Thread safety (SPEC, "Threads and sharing"; `docs/threads-plan.md`,
//! phase 2): whether a type is **sendable** (a value of it may move to
//! another thread) and **shareable** (several threads may use a `readonly`
//! reference to one value at once), after Rust's `Send` and `Sync`.
//!
//! Both are decided by structure, like copying: a type is one when every
//! part of it is. What the compiler cannot see through (`unsafe ref`, `ref
//! unknown`, a `@byte_buffer`, a format) is neither, and a type that keeps
//! such a part safe says so with a member hook, `@sendable` or
//! `@shareable`, whose `=>` body is a condition over its type parameters
//! ([`Checker::check_thread_hook`]). The hooks are read here, never
//! called, so they stay out of the hook table.
//!
//! `@is_sendable(T)` and `@is_shareable(T)` answer (`reflect.rs`);
//! `@require_sendable(T)` and `@require_shareable(T)` are `E100` when the
//! answer is no, naming the part in the way ([`Checker::blocker`]).

use lilac_ast::{BinOp, Expr, FuncBody};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::intrinsics::Intrinsic;
use lilac_hir::{HirCallee, HirExprKind};
use lilac_resolve::{DefId, DefKind};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::body::FnCx;
use crate::calls::Called;
use crate::reflect::Assumption;
use crate::{Checker, Requirement, MAX_RECURSION};

/// What a type may be across threads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Property {
    /// A value of it may move to another thread.
    Sendable,
    /// Several threads may use a `readonly` reference to one at once.
    Shareable,
}

impl Property {
    /// The property the hook `name` declares.
    pub(crate) fn of_hook(name: &str) -> Option<Self> {
        match name {
            "@sendable" => Some(Self::Sendable),
            "@shareable" => Some(Self::Shareable),
            _ => None,
        }
    }

    /// The property an intrinsic tests or requires.
    pub(crate) fn of_test(intrinsic: Intrinsic) -> Option<Self> {
        match intrinsic {
            Intrinsic::IsSendable | Intrinsic::RequireSendable => Some(Self::Sendable),
            Intrinsic::IsShareable | Intrinsic::RequireShareable => Some(Self::Shareable),
            _ => None,
        }
    }

    fn hook(self) -> &'static str {
        match self {
            Self::Sendable => "@sendable",
            Self::Shareable => "@shareable",
        }
    }

    /// What a type without it cannot be.
    fn refused(self) -> &'static str {
        match self {
            Self::Sendable => "sent to another thread",
            Self::Shareable => "shared between threads",
        }
    }
}

/// Whether the hook `name` is read, never called or overloaded, so it
/// stays out of the hook table ([`Checker::check_thread_hook`]).
pub(crate) fn is_read_hook(name: &str) -> bool {
    Property::of_hook(name).is_some()
}

/// What is known of each type across threads.
#[derive(Clone, Default)]
pub(crate) struct Threads {
    /// The answers that depend on no type still being decided.
    known: HashMap<(TypeId, Property), bool>,
    /// The types being decided, outermost first. One met again answers
    /// yes: its other parts decide.
    active: Vec<(TypeId, Property)>,
    /// The outermost of [`Threads::active`] that what was decided since it
    /// was last reset depends on (`usize::MAX`: none).
    depends_on: usize,
    /// What the tests around the requirement being checked prove. No
    /// answer is kept while there are any.
    assumed: Vec<(TypeId, Property)>,
    /// Set by the `E051` of a type whose hooks ask of ever larger types:
    /// everything after it answers yes, so it ends at once.
    limited: bool,
    /// The exclusive types laid out ([`Checker::note_exclusive`]).
    exclusive: HashSet<TypeId>,
    /// The closures that change a variable they use, and one each changes.
    pub changes: HashMap<TypeId, String>,
    /// The types already refused, so what follows from that is not reported
    /// too.
    pub refused: HashSet<TypeId>,
}

/// A part of the type `holder`: a field, a payload or an array's element.
struct Step {
    holder: TypeId,
    /// "field `counts`", "payload `Some`".
    what: String,
    ty: TypeRef,
    /// Whether it is an `unsafe ref`.
    is_unsafe: bool,
}

/// Why a type is not sendable or not shareable.
struct Blocker {
    /// The parts on the way there, innermost first.
    path: Vec<Step>,
    /// The type that says no, and as what.
    ty: TypeRef,
    property: Property,
    reason: Reason,
}

enum Reason {
    UnsafeRef,
    UnknownRef,
    Bytes,
    Format,
    /// A closure that changes this variable.
    Changes(String),
    /// Its hook says no; the first paragraph of the hook's `///`, if any.
    Hook(Option<String>),
}

impl Checker<'_> {
    /// Whether `ty` is `property`; `None` when a type parameter decides.
    pub(crate) fn thread_safe(
        &mut self,
        ty: TypeRef,
        property: Property,
        span: Span,
    ) -> Option<bool> {
        (!self.types.contains_param(ty.id)).then(|| self.part_is(ty, false, property, span))
    }

    /// Whether a part of type `ty` (`is_unsafe`: an `unsafe ref`) is
    /// `property`.
    fn part_is(&mut self, ty: TypeRef, is_unsafe: bool, property: Property, span: Span) -> bool {
        if ty.is_error() {
            // Reported where it failed.
            return true;
        }
        if self.types.is_opaque_ref(ty) {
            // Code does not change; `ref unknown` could be anything.
            return self.types.is_func(ty.id);
        }
        if ty.is_ref && is_unsafe {
            return false;
        }
        self.value_is(ty.id, through(ty, property), span)
    }

    /// Whether a value of the type `id` is `property`.
    fn value_is(&mut self, id: TypeId, property: Property, span: Span) -> bool {
        match self.types.kind(id) {
            TypeKind::Object(_) | TypeKind::Instance { .. } | TypeKind::Array { .. } => {}
            TypeKind::ByteBuffer | TypeKind::FormatArgs { .. } | TypeKind::Unknown => return false,
            _ => return true,
        }
        let key = (id, property);
        if self.threads.assumed.contains(&key) {
            return true;
        }
        // An assumption may change a no.
        let known = self.threads.known.get(&key).copied();
        if let Some(known) = known.filter(|known| *known || self.threads.assumed.is_empty()) {
            return known;
        }
        if let Some(depth) = self.threads.active.iter().position(|on| *on == key) {
            self.threads.depends_on = self.threads.depends_on.min(depth);
            return true;
        }
        if property == Property::Shareable && self.threads.changes.contains_key(&id) {
            return false;
        }
        if self.ensure_type(TypeRef::value(id), span).is_err() {
            // Reported where its layout failed.
            return true;
        }
        if self.threads.limited || self.grows_too_deep(id) {
            return true;
        }
        let depth = self.threads.active.len();
        let outer = std::mem::replace(&mut self.threads.depends_on, usize::MAX);
        self.threads.active.push(key);
        let answer = match self.thread_hook(id, property) {
            Some((hook, args)) => self.hook_says(hook, args),
            None => self
                .parts(id)
                .into_iter()
                .all(|part| self.part_is(part.ty, part.is_unsafe, property, span)),
        };
        self.threads.active.pop();
        let inner = self.threads.depends_on;
        if inner >= depth {
            self.threads.depends_on = outer;
            if self.threads.assumed.is_empty() {
                self.threads.known.insert(key, answer);
            }
        } else {
            self.threads.depends_on = outer.min(inner);
        }
        answer
    }

    /// Whether deciding `id` would put its definition past
    /// [`MAX_RECURSION`] times among the types being decided (`E051`): its
    /// hook asks of a type that keeps growing.
    fn grows_too_deep(&mut self, id: TypeId) -> bool {
        let Some((def, _)) = self.type_parts(id) else {
            return false;
        };
        let active = self.threads.active.iter();
        let repeats = active.filter(|(on, _)| self.type_parts(*on).is_some_and(|on| on.0 == def));
        if repeats.count() < MAX_RECURSION as usize {
            return false;
        }
        self.threads.limited = true;
        let (name, span) = (self.res.def(def).name.clone(), self.res.def(def).name_span);
        self.diags.report_now(
            Diagnostic::error(
                codes::E051,
                format!("whether a `{name}` may cross threads depends on ever larger types"),
            )
            .label(
                span,
                true,
                "decided by asking about another of itself, without end",
            )
            .help("its `@sendable` or `@shareable` should ask only about its own parameters"),
        );
        true
    }

    /// The parts of a structure, an either or an array.
    fn parts(&self, id: TypeId) -> Vec<Step> {
        if let TypeKind::Array { elem, .. } = self.types.kind(id) {
            return vec![Step {
                holder: id,
                what: "an element".to_owned(),
                ty: TypeRef::value(*elem),
                is_unsafe: false,
            }];
        }
        let part = |kind: &str, name: &str, ty: TypeRef| Step {
            holder: id,
            what: format!("{kind} `{name}`"),
            ty,
            is_unsafe: ty.is_ref && !self.types.is_opaque_ref(ty) && self.holds_unsafe(id, name),
        };
        if let Some(fields) = self.fields_of(id) {
            let kind = if self.is_union(id) {
                "payload"
            } else {
                "field"
            };
            return fields
                .iter()
                .map(|(name, ty)| part(kind, name, *ty))
                .collect();
        }
        self.variants_of(id)
            .into_iter()
            .flatten()
            .filter_map(|(name, payload)| Some(part("payload", &name, payload?)))
            .collect()
    }

    /// Whether the slot `name` of the type `id` is written `unsafe ref`,
    /// which every reference is that no scoped structure holds (`E072`).
    fn holds_unsafe(&self, id: TypeId, name: &str) -> bool {
        let Some((def, _)) = self.type_parts(id) else {
            return false;
        };
        let def = self.res.def(def);
        !def.is_scoped()
            || def.slots().iter().any(|slot| {
                let slot = self.res.def(*slot);
                slot.name == name && matches!(&slot.kind, DefKind::Field(ty) if ty.is_unsafe)
            })
    }

    /// The hook that declares whether `id` is `property`, and the type's
    /// arguments.
    fn thread_hook(&self, id: TypeId, property: Property) -> Option<(DefId, Vec<TypeRef>)> {
        self.read_hook(id, property.hook())
    }

    /// Notes the type `ty`, just laid out, when it is exclusive: a scoped
    /// structure declared `exclusive`, or one that holds such a value.
    pub(crate) fn note_exclusive(&mut self, ty: TypeRef) {
        if !self.is_scoped(ty.id) {
            return;
        }
        let fields = self.fields_of(ty.id).unwrap_or_default();
        let exclusive = self.declares_exclusive(ty.id)
            || fields
                .into_iter()
                .any(|(_, field)| self.is_exclusive(field));
        if exclusive {
            self.threads.exclusive.insert(ty.id);
        }
    }

    /// Whether a `ty` has what it borrows to itself while it lives
    /// (`places/loans.rs`).
    pub(crate) fn is_exclusive(&self, ty: TypeRef) -> bool {
        !ty.is_ref && self.threads.exclusive.contains(&ty.id)
    }

    /// Whether the program has laid out any exclusive type.
    pub(crate) fn any_exclusive(&self) -> bool {
        !self.threads.exclusive.is_empty()
    }

    fn declares_exclusive(&self, id: TypeId) -> bool {
        self.type_parts(id)
            .is_some_and(|(def, _)| self.res.def(def).is_exclusive())
    }

    /// What the exclusive type `ty` says to do in its way: the last
    /// paragraph of its `///`.
    pub(crate) fn exclusive_advice(&self, ty: TypeRef) -> Option<String> {
        if self.declares_exclusive(ty.id) {
            let (def, _) = self.type_parts(ty.id)?;
            let doc = self.res.def(def).doc.as_ref()?;
            return last_paragraph(&doc.text);
        }
        let fields = self.fields_of(ty.id)?;
        fields
            .into_iter()
            .filter(|(_, field)| !field.is_ref && self.is_scoped(field.id))
            .find_map(|(_, field)| self.exclusive_advice(field))
    }

    /// Whether an `@shareable` hook of `id`, or of a part of it, says no.
    /// (A plain `unsafe ref` says nothing of how it is used.)
    pub(crate) fn declares_unshareable(&mut self, id: TypeId) -> bool {
        let mut seen = lilac_span::hash::HashSet::default();
        let mut stack = vec![TypeRef::value(id)];
        while let Some(ty) = stack.pop() {
            if ty.is_ref || !seen.insert(ty.id) {
                continue;
            }
            let Some((hook, args)) = self.read_hook(ty.id, "@shareable") else {
                stack.extend(self.parts_of(ty));
                continue;
            };
            if !self.hook_says(hook, args) {
                return true;
            }
        }
        false
    }

    /// The hook `name` of the type `id` and the type's arguments.
    fn read_hook(&self, id: TypeId, name: &str) -> Option<(DefId, Vec<TypeRef>)> {
        let (def, args) = self.type_parts(id)?;
        let hook = self
            .res
            .def(def)
            .hooks()
            .iter()
            .copied()
            .find(|hook| self.res.def(*hook).name == name)?;
        Some((hook, args))
    }

    /// What the hook `hook` says of its type at `args`.
    fn hook_says(&mut self, hook: DefId, args: Vec<TypeRef>) -> bool {
        let Some(condition) = self.hook_condition(hook) else {
            // `check_thread_hook` reported its shape.
            return true;
        };
        let env = self.env_of(hook, args, None);
        self.with_env(env, |c| c.condition_holds(&condition))
    }

    fn hook_condition(&self, hook: DefId) -> Option<Expr> {
        match &self.res.def(hook).func()?.body {
            Some(FuncBody::Inline(condition)) => Some(condition.clone()),
            _ => None,
        }
    }

    /// The value of a hook's condition, in the hook's environment. What
    /// it cannot read was reported by [`Checker::check_thread_hook`], or is
    /// as the hook's body is checked, and counts as yes.
    fn condition_holds(&mut self, condition: &Expr) -> bool {
        match condition {
            Expr::Number(text, _) => !is_zero(text),
            Expr::Not { value, .. } => !self.condition_holds(value),
            Expr::BinOp { lhs, op, rhs, .. } => {
                let left = self.condition_holds(lhs);
                match op {
                    BinOp::And => left && self.condition_holds(rhs),
                    _ => left || self.condition_holds(rhs),
                }
            }
            Expr::Call { callee, args, .. } => {
                let Some((intrinsic, name)) = reflection_test(callee) else {
                    return true;
                };
                let mut fcx = FnCx::new(condition.span());
                match self.check_reflect(&mut fcx, intrinsic, name, args, condition.span()) {
                    Ok(Called::Value(answer)) => !matches!(answer.kind, HirExprKind::Int(0)),
                    _ => true,
                }
            }
            _ => true,
        }
    }

    /// The answer of `@is_sendable`, `@is_shareable` or `@is_scoped` of
    /// `arg`; `None` when a type parameter decides.
    pub(crate) fn check_thread_test(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        arg: &Expr,
    ) -> Result<Option<bool>, ErrorGuaranteed> {
        let ty = self.test_type(fcx, arg)?;
        let Some(property) = Property::of_test(intrinsic) else {
            let param = self.types.contains_param(ty.id);
            return Ok((!param).then(|| !ty.is_ref && self.is_scoped(ty.id)));
        };
        let answer = self.thread_safe(ty, property, arg.span());
        // Known true, a requirement holds anyway.
        fcx.tested = (answer != Some(true)).then(|| Assumption {
            owner: ty.id,
            name: String::new(),
            test: match through(ty, property) {
                Property::Sendable => Intrinsic::IsSendable,
                Property::Shareable => Intrinsic::IsShareable,
            },
            ty: Some(ty),
        });
        Ok(answer)
    }

    /// `@require_sendable(T)` or `@require_shareable(T)`: `E100` unless
    /// `T` is, or a test around the call says it is.
    pub(crate) fn check_requirement(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        self.intrinsic_arity(name, 1, args.len(), span)?;
        let Some(property) = Property::of_test(intrinsic) else {
            lilac_error::bug!(span, "`{name}` requires no property");
        };
        let ty = self.test_type(fcx, &args[0])?;
        self.threads.assumed = fcx
            .assumed
            .iter()
            .filter_map(|fact| Some((fact.owner, Property::of_test(fact.test)?)))
            .collect();
        let blocker = match self.thread_safe(ty, property, span) {
            Some(false) => Some(
                self.blocker(ty, false, property, span, &mut Vec::new())
                    .unwrap_or(Blocker {
                        path: Vec::new(),
                        ty,
                        property,
                        reason: Reason::Hook(None),
                    }),
            ),
            _ => None,
        };
        self.threads.assumed.clear();
        if let Some(blocker) = blocker {
            let error = self.report_blocker(ty, property, blocker, args[0].span());
            self.threads.refused.insert(ty.id);
            return Err(error);
        }
        Ok(Called::Call {
            callee: HirCallee::Intrinsic(intrinsic),
            args: Vec::new(),
            outs: Vec::new(),
        })
    }

    /// Why `ty`, which is not `property`, is not: the first part that is
    /// not, however deep. A hook that asks of another type leads there.
    /// `None` for one of the types `seen` on the way, which another part
    /// of it decides.
    fn blocker(
        &mut self,
        ty: TypeRef,
        is_unsafe: bool,
        property: Property,
        span: Span,
        seen: &mut Vec<(TypeId, Property)>,
    ) -> Option<Blocker> {
        let found = |ty, property, reason| {
            Some(Blocker {
                path: Vec::new(),
                ty,
                property,
                reason,
            })
        };
        if self.types.is_opaque_ref(ty) {
            return found(ty, property, Reason::UnknownRef);
        }
        if ty.is_ref && is_unsafe {
            return found(ty, property, Reason::UnsafeRef);
        }
        let property = through(ty, property);
        let value = TypeRef::value(ty.id);
        match self.types.kind(ty.id) {
            TypeKind::ByteBuffer => return found(value, property, Reason::Bytes),
            TypeKind::FormatArgs { .. } => return found(value, property, Reason::Format),
            _ => {}
        }
        if seen.contains(&(ty.id, property)) {
            return None;
        }
        seen.push((ty.id, property));
        let changed = self.threads.changes.get(&ty.id);
        if let Some(name) = changed.filter(|_| property == Property::Shareable) {
            return found(value, property, Reason::Changes(name.clone()));
        }
        if let Some((hook, args)) = self.thread_hook(ty.id, property) {
            let asked = self.hook_condition(hook).and_then(|condition| {
                let env = self.env_of(hook, args, None);
                self.with_env(env, |c| c.asked_of(&condition))
            });
            if let Some((ty, property)) = asked {
                return self.blocker(ty, false, property, span, seen);
            }
            let doc = self.res.def(hook).doc.as_ref();
            let why = doc.map(|doc| first_paragraph(&doc.text));
            return found(value, property, Reason::Hook(why));
        }
        for part in self.parts(ty.id) {
            if self.part_is(part.ty, part.is_unsafe, property, span) {
                continue;
            }
            let found = self.blocker(part.ty, part.is_unsafe, property, span, seen);
            if let Some(mut blocker) = found {
                blocker.path.push(part);
                return Some(blocker);
            }
        }
        None
    }

    /// The type a hook's false `condition` asks `@is_sendable` or
    /// `@is_shareable` of, and is told no: the first such side of an
    /// `and`. `None` when the hook itself says no.
    fn asked_of(&mut self, condition: &Expr) -> Option<(TypeRef, Property)> {
        match condition {
            Expr::BinOp {
                lhs,
                op: BinOp::And,
                rhs,
                ..
            } => {
                let side = if self.condition_holds(lhs) { rhs } else { lhs };
                self.asked_of(side)
            }
            Expr::Call { callee, args, .. } => {
                let property = Property::of_test(reflection_test(callee)?.0)?;
                let mut fcx = FnCx::new(condition.span());
                let ty = self.test_type(&mut fcx, args.first()?).ok()?;
                Some((ty, property))
            }
            _ => None,
        }
    }

    /// `E100`: `ty` is not `wanted`, because of `blocker`.
    fn report_blocker(
        &mut self,
        ty: TypeRef,
        wanted: Property,
        blocker: Blocker,
        span: Span,
    ) -> ErrorGuaranteed {
        let whole = self.show(ty);
        let shown = self.show(blocker.ty);
        let (property, hook) = (blocker.property.refused(), blocker.property.hook());
        let mut diagnostic = Diagnostic::error(
            codes::E100,
            format!("`{whole}` cannot be {}", wanted.refused()),
        )
        .label(span, true, "used across threads here");
        // Where it starts, and where it ends: the steps between are other
        // types' business.
        let mut steps: Vec<&Step> = blocker.path.iter().rev().collect();
        if steps.len() > 2 {
            steps.drain(1..steps.len() - 1);
        }
        for step in steps {
            let (holder, part) = (self.show_id(step.holder), self.show(step.ty));
            let part = if step.is_unsafe {
                format!("unsafe {part}")
            } else {
                part
            };
            diagnostic = diagnostic.note(format!("{} of `{holder}` is `{part}`", step.what));
        }
        let (reason, help) = match blocker.reason {
            Reason::UnsafeRef => (
                format!(
                    "an `unsafe {shown}` is not checked, so the compiler cannot tell that two \
                     threads never change one `{}` at the same time",
                    self.show_id(blocker.ty.id)
                ),
                Some(format!(
                    "a type that keeps its `unsafe ref` safe across threads says so: `{hook}: \
                     function () yes: @bit8 => 0x1`"
                )),
            ),
            Reason::UnknownRef => (
                "a `ref unknown` could point at anything, so the compiler cannot tell that it \
                 is safe on two threads"
                    .to_owned(),
                Some(format!(
                    "a type that keeps its `ref unknown` safe across threads says so: `{hook}: \
                     function () yes: @bit8 => 0x1`"
                )),
            ),
            Reason::Bytes => (
                "a `@byte_buffer` points at bytes it does not own, which another thread could \
                 change or free"
                    .to_owned(),
                Some("hold a value that owns its bytes, such as a string".to_owned()),
            ),
            Reason::Format => (
                "a format points at the values in its holes, which belong to this thread"
                    .to_owned(),
                Some("write it to a string first, and send that".to_owned()),
            ),
            Reason::Changes(name) => (
                format!("the closure changes `{name}`, and several threads would at once"),
                Some(format!(
                    "keep `{name}` in a `Sync.Mutex` or an atomic, or have each thread find a \
                     part of it"
                )),
            ),
            Reason::Hook(why) => (
                match why {
                    Some(why) => format!("`{shown}` cannot be {property}. {why}"),
                    None => format!("`{shown}` cannot be {property}: its `{hook}` says so"),
                },
                None,
            ),
        };
        diagnostic = diagnostic.note(reason);
        if let Some(help) = &help {
            diagnostic = diagnostic.help(help.clone());
        }
        self.emit_requirement(diagnostic, Requirement::Threads { help }, &[ty.id])
    }

    /// Checks the shape of a `@sendable` or `@shareable` hook (`E022`): in a type, once (`E020`), no parameters, a `@bit8` out, and a `=>` body
    /// of `@bit8` literals, reflection tests, `not`, `and` and `or`, which
    /// typeck reads without running anything.
    pub(crate) fn check_thread_hook(&mut self, hook: DefId) {
        let def = self.res.def(hook);
        let (name, name_span, parent) = (def.name.clone(), def.name_span, def.parent);
        let Some(decl) = def.func().cloned() else {
            return;
        };
        let Some(parent) = parent else {
            self.diags.emit(
                Diagnostic::error(codes::E022, format!("`{name}` must be declared in a type"))
                    .label(name_span, true, "at the top level it is about no type"),
            );
            return;
        };
        let first = self.res.def(parent).hooks().iter().copied();
        let first = first
            .map(|other| (other, self.res.def(other)))
            .find(|(_, other)| other.name == name);
        if let Some((_, first)) = first.filter(|(other, _)| *other != hook) {
            self.diags.emit(
                Diagnostic::error(codes::E020, format!("duplicate definition of `{name}`"))
                    .label(name_span, true, "redefined here")
                    .label(first.name_span, false, "first defined here"),
            );
            return;
        }
        let Ok(sig) = self.sig_of(hook) else {
            // `sig_of` reported it.
            return;
        };
        let shape = format!("`{name}` must be `{name}: function () yes: @bit8 => condition`");
        let problem = match &decl.body {
            _ if !sig.params.is_empty() => Some((name_span, "it takes no parameters")),
            _ if sig.returns != [Builtin::Bit8.value()] => {
                Some((name_span, "it gives one `@bit8`"))
            }
            Some(FuncBody::Inline(condition)) => {
                unreadable(condition).map(|span| (span, "not part of such a condition"))
            }
            _ => Some((name_span, "its body is a `=>` condition")),
        };
        if let Some((span, label)) = problem {
            self.diags.emit(
                Diagnostic::error(codes::E022, shape)
                    .label(span, true, label)
                    .help(
                        "the condition is made of `0x1`, `0x0`, tests such as \
                         `@is_sendable(T)`, `not`, `and` and `or`",
                    ),
            );
        }
    }
}

/// What a value reached through `ty` must be for `ty` to be `property`:
/// many threads may hold a `readonly`, so its value must be shareable; a
/// `ref` moves the access with it.
fn through(ty: TypeRef, property: Property) -> Property {
    if ty.is_readonly {
        Property::Shareable
    } else {
        property
    }
}

/// The reflection test `callee` names.
fn reflection_test(callee: &Expr) -> Option<(Intrinsic, &str)> {
    let Expr::Ident(name, _) = callee else {
        return None;
    };
    let intrinsic = Intrinsic::lookup(name).filter(|intrinsic| intrinsic.is_reflection())?;
    Some((intrinsic, name))
}

/// The first part of a hook's condition that is not one
/// ([`Checker::check_thread_hook`]).
fn unreadable(condition: &Expr) -> Option<Span> {
    match condition {
        // A `@bit8` literal, which the body's own check sizes.
        Expr::Number(..) => None,
        Expr::Not { value, .. } => unreadable(value),
        Expr::BinOp {
            lhs,
            op: BinOp::And | BinOp::Or,
            rhs,
            ..
        } => unreadable(lhs).or_else(|| unreadable(rhs)),
        Expr::Call { callee, .. } if reflection_test(callee).is_some() => None,
        _ => Some(condition.span()),
    }
}

/// Whether a number literal is zero (`0`, `0x0`, `0b00`).
fn is_zero(text: &str) -> bool {
    let digits = ["0x", "0X", "0b", "0B"]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text);
    digits.chars().all(|digit| matches!(digit, '0' | '_' | '.'))
}

/// A doc's first paragraph on one line.
fn first_paragraph(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .skip_while(|line| line.is_empty())
        .take_while(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A doc's last paragraph on one line; `None` for one with no text.
pub(crate) fn last_paragraph(text: &str) -> Option<String> {
    text.rsplit("\n\n")
        .find(|paragraph| !paragraph.trim().is_empty())
        .map(first_paragraph)
}

#[cfg(test)]
mod tests {
    use super::{first_paragraph, is_zero, last_paragraph};

    #[test]
    fn the_last_paragraph_of_a_doc() {
        assert_eq!(
            last_paragraph("A thread.\n\nJoin it\nfirst.\n").as_deref(),
            Some("Join it first.")
        );
        assert_eq!(last_paragraph("One.").as_deref(), Some("One."));
        assert_eq!(last_paragraph(""), None);
    }

    #[test]
    fn zero_is_read_in_every_base() {
        for text in ["0", "0x0", "0x00", "0b0"] {
            assert!(is_zero(text), "{text}");
        }
        for text in ["1", "0x1", "0b01", "0x10"] {
            assert!(!is_zero(text), "{text}");
        }
    }

    #[test]
    fn a_reason_is_the_docs_first_paragraph() {
        assert_eq!(first_paragraph("one\ntwo\n\nthree"), "one two");
    }
}
