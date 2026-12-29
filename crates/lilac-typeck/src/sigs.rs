//! Function signatures and the unit-global hook table.
//!
//! Hooks are one table for the whole unit, keyed by name; each overload is a
//! concrete instance with its concrete signature. Two overloads of one name
//! with identical signatures are `E020`. Hooks of a generic type are added per
//! instance when the type is instantiated (`types.rs`).

use lilac_error::{codes, Diagnostic};
use lilac_hir::{FuncKey, SemanticKind};
use lilac_resolve::{DefId, DefKind, FROM_VALUES};
use lilac_span::hash::HashSet;
use lilac_span::Span;
use lilac_ty::{Builtin, FuncSig, TypeId, TypeRef};

use crate::accesses::ACCESS_HOOKS;
use crate::closures::CALL_HOOK;
use crate::hooks::is_raii_hook;
use crate::threads::is_read_hook;
use crate::{Checker, Hook};

/// The binary operators' hooks (`+` to `>=`).
pub(crate) const BINARY_HOOKS: [&str; 9] = [
    "@add",
    "@sub",
    "@mul",
    "@div",
    "@mod",
    "@less_than",
    "@greater_than",
    "@less_than_or_equal",
    "@greater_than_or_equal",
];

/// `==`'s hook. Unlike the other operators', a pair of one type without
/// one compares bits (`@mem_eql`).
pub(crate) const EQL_HOOK: &str = "@eql";

/// The conversion that runs wherever its type is expected.
pub(crate) const CONVERSION_HOOK: &str = "@conversion";

/// The conversion that only `as` runs, which may lose something.
pub(crate) const CAST_HOOK: &str = "@cast";

/// `-x`'s hook.
pub(crate) const NEGATE_HOOK: &str = "@negate";

/// Whether `name` is an operator's hook: its parameters take the
/// operands, each by value or by `ref` (a borrow), and an overload is
/// known by its operand types alone.
pub(crate) fn is_operator_hook(name: &str) -> bool {
    BINARY_HOOKS.contains(&name) || name == EQL_HOOK || name == NEGATE_HOOK
}

/// Whether two operator hooks take the same operand types (`ref` or not).
fn same_operands(a: &FuncSig, b: &FuncSig) -> bool {
    a.params.len() == b.params.len() && a.params.iter().zip(&b.params).all(|(a, b)| a.id == b.id)
}

impl Checker<'_> {
    /// Resolves the declared signature of a function or hook: a template whose
    /// generic parameters (the owning type's, then its own) are `Param`.
    /// `None` after a diagnostic.
    pub(crate) fn collect_sig(&mut self, def: DefId) -> Option<FuncSig> {
        let d = self.res.def(def);
        let decl = d.func()?.clone();
        let is_generic = matches!(d.kind, DefKind::Hook(_)) && !d.generic_params.is_empty();
        if is_generic && !self.is_note_hook(def) {
            self.diags.emit(
                Diagnostic::error(
                    codes::E052,
                    "hook bindings must be concrete; generic hooks are rejected",
                )
                .label(d.span, true, "generic parameters here"),
            );
            return None;
        }
        if decl.failures.is_some() {
            let what = if decl.is_extern || decl.is_export {
                Some((codes::E028, "a C function cannot fail"))
            } else if matches!(d.kind, DefKind::Hook(_)) {
                Some((codes::E022, "a hook cannot fail"))
            } else {
                None
            };
            if let Some((code, message)) = what {
                self.diags.emit(
                    Diagnostic::error(code, message)
                        .label(d.name_span, true, "declared with `else` outs")
                        .help("return a `Result` instead"),
                );
                return None;
            }
        }
        let parent = d.parent;
        let env = self.env_of(def, Vec::new(), None);
        self.lengths.open = None;
        self.with_env(env, |c| {
            let mut ok = true;
            let mut slot = |c: &mut Self, param: &lilac_ast::Param| -> TypeRef {
                if !param.name.is_empty() {
                    c.record_semantic(leading(param.span, &param.name), SemanticKind::Param);
                }
                let is_self = param.name.is_empty() && param.ty.is_self();
                let ty = match (is_self, parent) {
                    (true, Some(owner)) => TypeRef::reference(c.template_of(owner).id),
                    _ => c
                        .implicit_param(def, param)
                        .unwrap_or_else(|| c.resolve_slot_syntax(&param.ty)),
                };
                ok &= !ty.is_error();
                ty
            };
            let params = decl.params.iter().map(|p| slot(c, p)).collect();
            // A function that can fail: the success outs, the failure outs,
            // then its `@bit8` flag (`HirFunc::failure`).
            let mut returns: Vec<TypeRef> = decl
                .returns
                .iter()
                .chain(decl.failures.iter().flatten())
                .map(|p| slot(c, p))
                .collect();
            // It is resolved once for every instance.
            if let Some(span) = c.lengths.open.take() {
                c.diags.emit(
                    Diagnostic::error(
                        codes::E093,
                        "a signature cannot work out a value from a generic parameter",
                    )
                    .label(span, true, "only a parameter's name can stand here")
                    .help("take the result as a generic parameter of its own"),
                );
                return None;
            }
            for (out, ty) in decl
                .returns
                .iter()
                .chain(decl.failures.iter().flatten())
                .zip(&returns)
            {
                ok &= c.format_place(*ty, out.ty.span, "an out").is_ok();
            }
            if decl.failures.is_some() {
                returns.push(Builtin::Bit8.value());
            }
            let sig = ok.then_some(FuncSig { params, returns })?;
            if matches!(c.res.def(def).kind, DefKind::Func(_)) {
                match c.res.def(def).name.as_str() {
                    FROM_VALUES => c.check_maker(def, &sig).ok()?,
                    name if name.starts_with('@') => c.check_body_function(def, &sig).ok()?,
                    _ => {}
                }
            }
            Some(sig)
        })
    }

    /// Collects every hook of a non-generic owner (or top level) into the
    /// table and queues its body (parks it under [`Worklist::park_hooks`],
    /// and a library's that may go unused: [`Self::waits_for_use`]).
    /// Aliases are resolved first (a
    /// selector, which parks hooks, leaves them to their first use). What needs an array length that is
    /// computed comes after every other hook, which the length may call.
    pub(crate) fn collect_hooks(&mut self) {
        let late = self.computed_length_types();
        let aliases = !self.work.park_hooks;
        if aliases {
            self.resolve_aliases(&late);
        }
        let (later, first): (Vec<DefId>, Vec<DefId>) = self
            .res
            .hooks
            .iter()
            .partition(|def| self.needs_length(**def, &late));
        self.collect_hooks_of(&first);
        self.layouts.decides_hooks = true;
        self.decide_hooks();
        if aliases && !late.is_empty() {
            self.resolve_aliases(&HashSet::default());
        }
        self.collect_hooks_of(&later);
    }

    fn collect_hooks_of(&mut self, hooks: &[DefId]) {
        for &def in hooks {
            if is_read_hook(&self.res.def(def).name) {
                self.check_thread_hook(def);
            }
            if self.is_note_hook(def) {
                self.collect_note(def, self.work.park_hooks || self.waits_for_use(def));
                continue;
            }
            let d = self.res.def(def);
            let generic_owner = d
                .parent
                .is_some_and(|parent| !self.res.def(parent).generic_params.is_empty());
            if generic_owner {
                // Validated per instance; a generic own parameter list is still
                // rejected up front.
                if !d.generic_params.is_empty() {
                    let _ = self.sig_of(def);
                }
                continue;
            }
            let span = d.span;
            let key = FuncKey::plain(def);
            // Glue and the program's start call these, with no use to see.
            let is_called_unseen =
                is_raii_hook(&d.name) || lilac_hir::platform_hook_symbol(&d.name).is_some();
            let waits = self.waits_for_use(def) && !is_called_unseen;
            let registered = if self.work.park_hooks || waits {
                self.park(key.clone(), span)
            } else {
                self.request(key.clone(), span)
            };
            if let Ok(sig) = registered {
                self.add_hook(&key, sig);
            }
        }
    }

    /// Validates a hook's shape and adds it to the table (`E020` on an
    /// identical signature).
    pub(crate) fn add_hook(&mut self, key: &FuncKey, sig: FuncSig) {
        let def = self.res.def(key.def);
        let name = def.name.clone();
        let span = def.span;
        // Read, never called or overloaded (`threads.rs`).
        if is_read_hook(&name) {
            return;
        }
        if !self.hook_shape_ok(&name, key, &sig) {
            return;
        }
        // A platform hook has one definition, whatever its signature.
        let platform = is_platform_hook(&name);
        let operator = is_operator_hook(&name);
        if let Some(previous) = self.overloads(&name).iter().find(|hook| {
            platform
                || if operator {
                    same_operands(&hook.sig, &sig)
                } else {
                    hook.sig.params == sig.params && hook.sig.returns == sig.returns
                }
        }) {
            let previous = previous.span;
            let diagnostic = if platform {
                Diagnostic::error(
                    codes::E034,
                    format!("`{name}` is defined more than once in the program"),
                )
                .label(span, true, "defined again here")
                .label(previous, false, "first defined here")
                .note("a program has one of each platform hook; mount at most one runtime library")
            } else {
                let diagnostic =
                    Diagnostic::error(codes::E020, format!("duplicate definition of `{name}`"))
                        .label(span, true, "redefined here")
                        .label(previous, false, "first defined here");
                if operator {
                    diagnostic.note(
                        "an operator's overloads differ in their operand types; \
                         taking one by `ref` or returning another type does not count",
                    )
                } else {
                    diagnostic
                }
            };
            self.diags.emit(diagnostic);
            return;
        }
        self.check_one_conversion(&name, &sig, span);
        let hook = Hook {
            key: key.clone(),
            sig,
            span,
        };
        self.decls.hooks.add(name, hook);
    }

    /// `E020` when one pair of types has both a `@conversion` and a `@cast`:
    /// `as` would never run the second.
    fn check_one_conversion(&mut self, name: &str, sig: &FuncSig, span: Span) {
        let other = match name {
            CONVERSION_HOOK => CAST_HOOK,
            CAST_HOOK => CONVERSION_HOOK,
            _ => return,
        };
        let (from, to) = (sig.params[0].id, sig.returns[0].id);
        let Some(previous) = self
            .decls
            .hooks
            .taking(other, 0, from)
            .find(|hook| hook.sig.returns[0].id == to)
            .map(|hook| hook.span)
        else {
            return;
        };
        let (from, to) = (self.show_id(from), self.show_id(to));

        self.diags.emit(
            Diagnostic::error(
                codes::E020,
                format!("`{from}` converts to `{to}` with a `@conversion` and a `@cast`"),
            )
            .label(span, true, "defined again here")
            .label(previous, false, format!("the `{other}` is here"))
            .note("`as` runs either, so one is enough: `@conversion` also runs without `as`"),
        );
    }

    /// Checks the fixed shapes of `@conversion`, `@format`, `@eql` and the
    /// RAII hooks.
    fn hook_shape_ok(&mut self, name: &str, key: &FuncKey, sig: &FuncSig) -> bool {
        let def = self.res.def(key.def);
        let span = def.span;
        let owner = def
            .parent
            .map(|parent| self.type_of_def(parent, key.args.clone()));
        let fail = |c: &mut Self, msg: &str, label: &str| {
            c.diags
                .emit(Diagnostic::error(codes::E022, msg.to_owned()).label(
                    span,
                    true,
                    label.to_owned(),
                ));
            false
        };
        let by_value = |ty: &TypeRef| !ty.is_ref;
        if is_platform_hook(name) {
            return self.platform_hook_shape_ok(name, key, sig);
        }
        if let Some((msg, label)) = signature_shape_problem(name, sig) {
            return fail(self, msg, label);
        }
        match name {
            "@init" => {
                self.diags.emit(
                    Diagnostic::error(codes::E056, "there is no `@init` hook")
                        .label(
                            self.res.def(key.def).name_span,
                            true,
                            "make this a static function",
                        )
                        .help(
                            "name it (`new: function (...) value: Type`) and declare \
                             `variable: Type.new(...)`",
                        ),
                );
                return false;
            }
            "@on_drop" | "@on_copy" | "@on_override" => {
                let target = owner.map(|owner| owner.id).or_else(|| {
                    sig.params
                        .first()
                        .filter(|param| param.is_ref)
                        .map(|param| param.id)
                });
                let self_ref = |ty: &TypeRef| ty.is_ref && Some(ty.id) == target;
                let (shaped, msg) = match name {
                    "@on_drop" => (
                        sig.params.len() == 1 && self_ref(&sig.params[0]) && sig.returns.is_empty(),
                        "`@on_drop` needs exactly one `ref Self` parameter and no returns",
                    ),
                    "@on_copy" => (
                        sig.params.len() == 1
                            && self_ref(&sig.params[0])
                            && sig.returns.len() == 1
                            && by_value(&sig.returns[0])
                            && Some(sig.returns[0].id) == target,
                        "`@on_copy` needs exactly one `ref Self` parameter and returns `Self`",
                    ),
                    _ => (
                        sig.params.len() == 2
                            && self_ref(&sig.params[0])
                            && self_ref(&sig.params[1])
                            && sig.returns.is_empty(),
                        "`@on_override` needs exactly two `ref Self` parameters and no returns",
                    ),
                };
                if !shaped {
                    let label = format!("bad `{name}` shape");
                    return fail(self, msg, &label);
                }
            }
            CALL_HOOK if !self.call_hook_ok(key, sig) => {
                let msg = "`@call` is a structure's own hook, its only one, and takes `self` first";
                return fail(self, msg, "bad `@call` shape");
            }
            name if ACCESS_HOOKS.contains(&name) => {
                let is_self = |ty: &TypeRef| ty.is_ref && owner.is_some_and(|own| own.id == ty.id);
                if sig.params.len() != 1 || !is_self(&sig.params[0]) || !sig.returns.is_empty() {
                    let msg =
                        format!("`{name}` is a type's own hook, with only `self` and no returns");
                    let label = format!("bad `{name}` shape");
                    return fail(self, &msg, &label);
                }
                let siblings = self.res.def(key.def).parent.map(|parent| {
                    let hooks = self.res.def(parent).hooks();
                    let names = hooks.iter().map(|hook| self.res.def(*hook).name.clone());
                    names.collect::<Vec<_>>()
                });
                let missing = ACCESS_HOOKS
                    .iter()
                    .find(|other| siblings.iter().flatten().all(|have| have != *other));
                if let Some(missing) = missing {
                    let msg = format!("`{name}` needs `{missing}` beside it");
                    return fail(self, &msg, "the access hooks come together");
                }
            }
            _ => {}
        }
        true
    }

    /// Checks a platform hook: top-level, with its fixed signature
    /// (`@entry(count, arguments, environment)`, `@test_entry` alike,
    /// `@exit(@bit32)`, `@compiler_print(M)`, where `M` is `@byte_buffer`
    /// or an `@format_args(W)`, no returns), else `E022`.
    fn platform_hook_shape_ok(&mut self, name: &str, key: &FuncKey, sig: &FuncSig) -> bool {
        let def = self.res.def(key.def);
        let span = def.span;
        let (message, label) = if def.parent.is_some() {
            (
                format!("`{name}` must be defined at the top level"),
                "platform hooks belong to the program, not a type".to_owned(),
            )
        } else {
            // Each parameter: its builtin type, and whether it is a `ref`.
            let (expected, want): (&[(Builtin, bool)], _) = match name {
                "@test_entry" => (
                    &[
                        (Builtin::BitNative, false),
                        (Builtin::Unknown, true),
                        (Builtin::Unknown, true),
                    ],
                    "`@test_entry: function(count: @bit_native, arguments: ref unknown, \
                     environment: ref unknown) nothing`",
                ),
                "@entry" => (
                    &[
                        (Builtin::BitNative, false),
                        (Builtin::Unknown, true),
                        (Builtin::Unknown, true),
                    ],
                    "`@entry: function(count: @bit_native, arguments: ref unknown, \
                     environment: ref unknown) nothing`",
                ),
                "@exit" => (
                    &[(Builtin::Bit32, false)],
                    "`@exit: function(code: @bit32) never` (or `nothing`)",
                ),
                "@connect" => (
                    &[(Builtin::Unknown, true)],
                    "`@connect: function(host: ref unknown) connected: @bit8`",
                ),
                "@disconnect" => (&[], "`@disconnect: function() nothing`"),
                "@panic_head" => (&[], "`@panic_head: function() nothing`"),
                _ => (
                    &[(Builtin::ByteBuffer, false)],
                    "`@compiler_print: function(text: M) nothing`, where `M` is \
                     `@byte_buffer` or an `@format_args(W)`",
                ),
            };
            // `@compiler_print`'s message may be a format instead.
            let format_message = |param: &TypeRef| {
                name == "@compiler_print" && self.format_writer(param.id).is_some()
            };
            // `@connect` alone has an out: whether it connected.
            let returns_ok = if name == "@connect" {
                matches!(sig.returns.as_slice(), [out] if !out.is_ref && out.id == Builtin::Bit8.id())
            } else {
                sig.returns.is_empty()
            };
            let shaped = returns_ok
                && sig.params.len() == expected.len()
                && sig
                    .params
                    .iter()
                    .zip(expected)
                    .all(|(param, (ty, is_ref))| {
                        param.is_ref == *is_ref && (param.id == ty.id() || format_message(param))
                    });
            if shaped {
                return true;
            }
            (
                format!("`{name}` must be {want}"),
                format!("bad `{name}` shape"),
            )
        };
        self.diags
            .emit(Diagnostic::error(codes::E022, message).label(span, true, label));
        false
    }

    /// The `@compiler_print` hook's parameter type, which `@panic` takes
    /// (`HirProgram::panic_message`); `None` when the program defines none,
    /// and `@panic` takes a `@byte_buffer`.
    pub(crate) fn panic_hook_message(&self) -> Option<TypeId> {
        let hook = self.decls.hooks.all("@compiler_print").first()?;
        hook.sig.params.first().map(|param| param.id)
    }

    /// The `@format` hook that writes a `@bit_native` into a panic's
    /// message (`HirProgram::index_format`).
    pub(crate) fn panic_index_format(&self) -> Option<FuncKey> {
        let message = self.panic_hook_message()?;
        let lilac_ty::TypeKind::FormatArgs { writer } = *self.types.kind(message) else {
            return None;
        };
        let writes_index = |hook: &Hook| match hook.sig.params.as_slice() {
            [value, out] => value.id == Builtin::BitNative.id() && out.id == writer,
            _ => false,
        };

        self.overloads("@format")
            .iter()
            .find(|hook| writes_index(hook))
            .map(|hook| hook.key.clone())
    }

    /// The overloads of hook `name` (empty when none exist).
    pub(crate) fn overloads(&self, name: &str) -> &[Hook] {
        self.decls.hooks.all(name)
    }
}

/// What is wrong with the signature of a `@conversion`, `@format` or
/// `@eql` hook (the shapes that need no owner): the message and label.
fn signature_shape_problem(name: &str, sig: &FuncSig) -> Option<(&'static str, &'static str)> {
    let by_value = |ty: &TypeRef| !ty.is_ref;
    let (shaped, problem) = match name {
        CONVERSION_HOOK | CAST_HOOK => (
            sig.params.len() == 1
                && sig.returns.len() == 1
                && (by_value(&sig.params[0]) || sig.params[0].is_readonly)
                && by_value(&sig.returns[0]),
            (
                "a conversion needs exactly one parameter, by value or `readonly`, and one by-value return",
                "bad conversion shape",
            ),
        ),
        "@format" => (
            sig.params.len() == 2
                && sig.returns.is_empty()
                && sig.params.iter().all(|param| param.is_ref)
                && sig.params[0].id != Builtin::Unknown.id(),
            (
                "`@format` needs exactly two parameters, `ref T` (not `unknown`) and `ref W`, and no returns",
                "bad `@format` shape",
            ),
        ),
        // A misshapen `@eql` would never bind, and `==` would compare bits
        // without a word.
        EQL_HOOK => (
            sig.params.len() == 2 && sig.returns.len() == 1,
            (
                "`@eql` needs exactly two parameters and one return",
                "bad `@eql` shape",
            ),
        ),
        _ => return None,
    };
    (!shaped).then_some(problem)
}

/// The leading `len(name)` bytes of a slot span (slots begin at their name).
pub(crate) fn leading(span: Span, name: &str) -> Span {
    let len = u32::try_from(name.len()).unwrap_or(u32::MAX);
    Span::new(span.lo.0, span.lo.0.saturating_add(len), span.file)
}

/// Whether `name` is a platform hook ([`lilac_hir::platform_hook_symbol`]).
pub(crate) fn is_platform_hook(name: &str) -> bool {
    lilac_hir::platform_hook_symbol(name).is_some()
}
