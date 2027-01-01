//! Type syntax, concrete type layouts, and generic type instances.
//!
//! Every concrete object/enum type that occurs gets a [`Layout`] the first time
//! it is mentioned (`ensure_type`). For an instance of a generic type that is
//! also when its member hooks are instantiated and registered, so operators,
//! conversions and RAII hooks of `Box[@bit32]` exist as soon as the type does.

use lilac_ast::{FuncType, Type as AstType, TypeShape};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{FuncKey, HirPattern, Layout, SemanticKind, TypeHooks};
use lilac_resolve::{DefId, DefKind};
use lilac_span::hash::HashSet;
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::generics::Failure;
use crate::hooks::is_raii_hook;
use crate::paths::path_tail;
use crate::state::DeferredType;
use crate::stored::Holder;
use crate::{Checker, TypeState, MAX_RECURSION, MAX_TYPE_NESTING};

impl Checker<'_> {
    /// Resolves type syntax in the current environment: generic parameter
    /// names become the environment's arguments (or `Param` placeholders in a
    /// template), and every type mentioned gets its layout: a template's
    /// too, unsized, so its fields and variants are known
    /// (`o: Optional[ref T] = .None` in a generic body).
    pub(crate) fn resolve_type(&mut self, ty: &AstType) -> TypeRef {
        let template = self.resolve_syntax(ty);
        self.instantiate_syntax(template, ty)
    }

    /// `resolved`, the generic argument written at `ty`, unless it is a
    /// reference: that is `E087`, for `ref`s of every kind, so a generic
    /// parameter is always a by-value type and a `ref T` always one
    /// reference. A structure wrapping the reference passes.
    pub(crate) fn refuse_reference_argument(&mut self, resolved: TypeRef, ty: &AstType) -> TypeRef {
        if !resolved.is_ref || resolved.is_error() {
            return resolved;
        }
        let shown = self.show(resolved);
        self.diags.emit(
            Diagnostic::error(
                codes::E087,
                format!("a generic argument cannot be a reference, found `{shown}`"),
            )
            .label(ty.span, true, "a reference")
            .help("wrap it in a structure with a `ref` field, or own the value through `Shared`"),
        );
        TypeRef::ERROR
    }

    /// [`Checker::resolve_type`] for a slot that declares a reference (a
    /// local, a capture, a scoped structure's field): `readonly T` is
    /// allowed ([`Checker::resolve_slot_syntax`]).
    pub(crate) fn resolve_slot_type(&mut self, ty: &AstType) -> TypeRef {
        let template = self.resolve_slot_syntax(ty);
        self.instantiate_syntax(template, ty)
    }

    /// The resolved `template` of `ty` at the environment's arguments,
    /// laid out.
    pub(crate) fn instantiate_syntax(&mut self, template: TypeRef, ty: &AstType) -> TypeRef {
        if template.is_error() {
            return template;
        }
        let resolved = if self.env.args.is_empty() {
            template
        } else {
            let args = self.env.args.clone();
            self.types.substitute(template, &args)
        };
        if self.ensure_syntax(resolved, ty).is_err() {
            return TypeRef::ERROR;
        }
        resolved
    }

    /// [`Self::ensure_type`] for a type resolved from `syntax`: an array
    /// written in it is laid out at its own length, so an array too large
    /// for the target (`E067`) is reported at the length that made it so.
    fn ensure_syntax(&mut self, ty: TypeRef, syntax: &AstType) -> Result<(), ErrorGuaranteed> {
        self.ensure_written(ty, syntax, true)
    }

    fn ensure_written(
        &mut self,
        ty: TypeRef,
        syntax: &AstType,
        defer: bool,
    ) -> Result<(), ErrorGuaranteed> {
        let (TypeShape::Array { element, len }, TypeKind::Array { elem, .. }) =
            (&syntax.shape, self.types.kind(ty.id).clone())
        else {
            return self.ensure(ty, syntax.span, defer);
        };
        if defer && ty.is_ref && !self.layouts.type_stack.is_empty() {
            self.layouts.deferred_refs.push(DeferredType {
                ty,
                span: syntax.span,
                syntax: Some(syntax.clone()),
            });
            return Ok(());
        }
        self.ensure_written(TypeRef::value(elem), element, defer)?;
        self.lay_out_array(ty.id, len.span())
    }

    /// Resolves type syntax to a template (parameters stay `Param`).
    /// `readonly` is written only where a reference is declared
    /// ([`Checker::resolve_slot_syntax`]): here it is `E082`, and the type
    /// recovers as the `ref` it also is.
    pub(crate) fn resolve_syntax(&mut self, ty: &AstType) -> TypeRef {
        if ty.is_readonly {
            self.readonly_misplaced(ty);
        }
        self.resolve_shape(ty)
    }

    /// [`Checker::resolve_syntax`] without its check of `readonly`.
    pub(crate) fn resolve_shape(&mut self, ty: &AstType) -> TypeRef {
        match &ty.shape {
            // The parser reported the one; a closure takes the other from its place.
            TypeShape::Omitted | TypeShape::Error => TypeRef::ERROR,
            TypeShape::Value(value) => {
                self.diags.emit(
                    Diagnostic::error(codes::E023, "expected a type, found a value").label(
                        value.span(),
                        true,
                        "a value here",
                    ),
                );
                TypeRef::ERROR
            }
            TypeShape::Function(func) => {
                if !ty.is_ref {
                    self.bare_function_type(ty);
                }
                let id = self.resolve_function(func);
                // A bare one recovers as the reference it should be.
                self.function_value(ty, TypeRef::reference(id))
            }
            TypeShape::Array { element, len } => self.resolve_array(ty, element, len),
            TypeShape::Vector { element, len } => self.resolve_vector(ty, element, len),
            TypeShape::FormatArgs { writer } => self.resolve_format_args(ty, writer),
            // Outside a method's receiver, `self` names no type.
            TypeShape::SelfType => self.resolve_named(ty, "self", &[], false),
            TypeShape::Named { name, args } => self.resolve_named(ty, name, args, false),
        }
    }

    /// The function type `func` spells, failure outs included. Only an
    /// alias's target may be one without `ref`, and only it may fail;
    /// every other caller checks both ([`Checker::function_value`]). One of a type
    /// that failed is the error type, as a list of it is.
    pub(crate) fn resolve_function(&mut self, func: &FuncType) -> TypeId {
        let params: Vec<TypeRef> = func
            .params
            .iter()
            .map(|slot| self.resolve_slot_syntax(&slot.ty))
            .collect();
        let mut slots = |slots: &[lilac_ast::Param]| -> Vec<TypeRef> {
            slots
                .iter()
                .map(|slot| self.resolve_slot_syntax(&slot.ty))
                .collect()
        };
        let returns = slots(&func.returns);
        let failures = func.failures.as_deref().map(slots);
        let mut all = params
            .iter()
            .chain(&returns)
            .chain(failures.iter().flatten());
        if all.any(|ty| ty.is_error()) {
            return TypeId::ERROR;
        }
        self.types
            .intern_function(params, returns, failures, func.is_export)
    }

    /// `ty`, the type of a value written at `syntax`: a function type that
    /// can fail is `E057`, since no function value can fail yet.
    pub(crate) fn function_value(&mut self, syntax: &AstType, ty: TypeRef) -> TypeRef {
        let TypeKind::Func {
            failures: Some(_), ..
        } = self.types.kind(ty.id)
        else {
            return ty;
        };
        self.diags.emit(
            Diagnostic::error(codes::E057, "a function value cannot fail")
                .label(syntax.span, true, "this function type has `else` outs")
                .help(
                    "only a named function can fail: call it directly, or wrap the call in a function that handles the failure",
                ),
        );
        TypeRef::ERROR
    }

    /// `E077` for a function type written without `ref`, at `ty`: its fix
    /// inserts the `ref`.
    fn bare_function_type(&mut self, ty: &AstType) {
        let keyword = if ty.name_span.is_dummy() {
            ty.span
        } else {
            ty.name_span
        };
        self.diags.emit(
            Diagnostic::error(codes::E077, "a function type is a value only behind `ref`")
                .label(keyword, true, "write `ref function`")
                .fix(
                    Span::new(ty.span.lo.0, ty.span.lo.0, ty.span.file),
                    "ref ",
                    "a function value is a reference to its code: add `ref`",
                ),
        );
    }

    /// `E077` for an alias of a function type used without `ref`, at `ty`.
    fn bare_function_alias(&mut self, ty: &AstType, name: &str) {
        self.diags.emit(
            Diagnostic::error(
                codes::E077,
                format!("`{name}` is a function type, a value only behind `ref`"),
            )
            .label(ty.span, true, format!("write `ref {name}`"))
            .fix(
                Span::new(ty.span.lo.0, ty.span.lo.0, ty.span.file),
                "ref ",
                "a function value is a reference to its code: add `ref`",
            ),
        );
    }

    /// The type `ty`, a use of the alias `def` named `name`, stands for.
    /// `bare_function` as in [`Checker::resolve_named`].
    fn resolve_alias_use(
        &mut self,
        ty: &AstType,
        name: &str,
        def: DefId,
        args: &[AstType],
        bare_function: bool,
    ) -> TypeRef {
        if args.len() != self.res.def(def).generic_params.len() {
            self.arity_error(ty.span, name, Some(def), args.len());
            return TypeRef::ERROR;
        }
        let Some(args) = self.argument_list(def, args) else {
            return TypeRef::ERROR;
        };
        // The alias's own error was reported at its declaration.
        let mut target = self.alias_type(def, ty.name_span);
        if target.is_error() {
            return TypeRef::ERROR;
        }
        if !args.is_empty() {
            target = self.types.substitute(target, &args);
        }
        if target.is_ref && ty.is_ref {
            self.diags.emit(
                Diagnostic::error(
                    codes::E087,
                    format!("`{name}` is already a reference; it cannot take `ref`"),
                )
                .label(ty.span, true, format!("write `{name}`"))
                .help("double references are invalid unless wrapped inside a structure"),
            );
            return TypeRef::ERROR;
        }
        // A bare function type lives only behind `ref`, but an alias's
        // target (`bare_function`) names one as it is.
        let bare = !target.is_ref && !ty.is_ref && self.types.is_func(target.id);
        if bare && bare_function {
            return target;
        }
        if bare {
            self.bare_function_alias(ty, name);
        }
        let value = TypeRef {
            id: target.id,
            is_ref: ty.is_ref || target.is_ref || bare,
            is_readonly: false,
        };
        self.function_value(ty, value)
    }

    /// Resolves a named type: a generic parameter, a builtin, or an
    /// object/enum with its arguments. `bare_function`: an alias of a bare
    /// function type may be named without `ref` (an alias's target).
    pub(crate) fn resolve_named(
        &mut self,
        ty: &AstType,
        name: &str,
        args: &[AstType],
        bare_function: bool,
    ) -> TypeRef {
        let name_span = path_tail(ty.name_span, name);
        if !ty.name_span.is_dummy() {
            let kind = if self.types.builtin(name).is_some() {
                SemanticKind::BuiltinType
            } else {
                SemanticKind::UserType
            };
            self.record_semantic(name_span, kind);
        }
        if self.value_param(name).is_some() {
            self.diags.emit(
                Diagnostic::error(codes::E023, format!("`{name}` is a value, not a type")).label(
                    ty.span,
                    true,
                    "expected a type",
                ),
            );
            return TypeRef::ERROR;
        }
        if let Some(index) = self.env.param(name) {
            if !args.is_empty() {
                self.arity_error(ty.span, name, None, args.len());
                return TypeRef::ERROR;
            }
            return TypeRef {
                is_ref: ty.is_ref,
                ..self.env_param(index)
            };
        }
        if let Some(id) = self.types.builtin(name) {
            if !args.is_empty() {
                self.arity_error(ty.span, name, None, args.len());
                return TypeRef::ERROR;
            }
            if name == "unknown" && !ty.is_ref {
                self.diags.emit(
                    Diagnostic::error(codes::E023, "`unknown` can only live behind a reference")
                        .label(ty.span, true, "write `ref unknown`"),
                );
                return TypeRef::ERROR;
            }
            return TypeRef {
                id,
                is_ref: ty.is_ref,
                is_readonly: false,
            };
        }
        let Ok(found) = self.lookup_item(name, ty.name_span) else {
            return TypeRef::ERROR;
        };
        if let Some(def) = found.filter(|def| matches!(self.res.def(*def).kind, DefKind::Alias(_)))
        {
            self.record_use(name_span, def);
            return self.resolve_alias_use(ty, name, def, args, bare_function);
        }
        let Some(def) = found.filter(|def| self.res.def(*def).is_type()) else {
            let diagnostic = Diagnostic::error(codes::E023, format!("unknown type `{name}`"))
                .label(ty.span, true, "no such type in scope");
            let diagnostic = if name == "@format_args" {
                diagnostic
                    .help("a format names the type its holes are written into: `@format_args(W)`")
            } else if self.is_owner_param(name) {
                self.owner_param_note(diagnostic, name)
            } else {
                self.suggest_type(diagnostic, name, ty.name_span)
            };
            self.diags.emit(diagnostic);
            return TypeRef::ERROR;
        };
        self.record_use(name_span, def);
        if args.len() != self.res.def(def).generic_params.len() {
            self.arity_error(ty.span, name, Some(def), args.len());
            return TypeRef::ERROR;
        }
        let Some(resolved_args) = self.argument_list(def, args) else {
            return TypeRef::ERROR;
        };
        let mut resolved = self.type_of_def(def, resolved_args);
        resolved.is_ref = ty.is_ref;
        resolved
    }

    /// The types of `args`, which are given to `def`; `None` after an error.
    fn argument_list(&mut self, def: DefId, args: &[AstType]) -> Option<Vec<TypeRef>> {
        let mut resolved = Vec::with_capacity(args.len());
        for (position, arg) in args.iter().enumerate() {
            let arg = self.argument_syntax(def, position, arg);
            if arg.is_error() {
                return None;
            }
            resolved.push(arg);
        }
        Some(resolved)
    }

    /// Whether `name` is a generic parameter of the type being checked that
    /// is not in scope: only a member constant is checked with its type as
    /// owner but without the type's parameters.
    pub(crate) fn is_owner_param(&self, name: &str) -> bool {
        self.env.owner.is_some_and(|owner| {
            self.env.param(name).is_none()
                && self
                    .res
                    .def(owner)
                    .generic_params
                    .iter()
                    .any(|param| param == name)
        })
    }

    /// Says why a member constant cannot name its type's parameter `name`.
    pub(crate) fn owner_param_note(&self, diagnostic: Diagnostic, name: &str) -> Diagnostic {
        let owner = self
            .env
            .owner
            .map_or("", |owner| self.res.def(owner).name.as_str());
        diagnostic.note(format!(
            "a constant of `{owner}` is one value for every instance of it, so it cannot name `{name}`"
        ))
    }

    /// `E044` for a type applied to the wrong number of arguments.
    pub(crate) fn arity_error(&mut self, span: Span, name: &str, def: Option<DefId>, found: usize) {
        let declared = def.map_or_else(Vec::new, |def| self.res.def(def).generic_params.clone());
        let noun = if declared.len() == 1 {
            "argument"
        } else {
            "arguments"
        };
        let mut diagnostic = Diagnostic::error(
            codes::E044,
            format!("wrong number of generic arguments for `{name}`"),
        )
        .label(
            span,
            true,
            format!("expected {} generic {noun}, found {found}", declared.len()),
        );
        match def {
            Some(def) if !declared.is_empty() => {
                diagnostic = diagnostic.label(
                    self.res.def(def).span,
                    false,
                    format!("declared with `[{}]`", declared.join(", ")),
                );
            }
            _ => diagnostic = diagnostic.note(format!("`{name}` is not generic")),
        }
        self.diags.emit(diagnostic);
    }

    /// The type `def[args]` (a plain object/enum when `args` is empty).
    pub(crate) fn type_of_def(&mut self, def: DefId, args: Vec<TypeRef>) -> TypeRef {
        let name = self.res.qualified_name(def);
        self.types.set_object_name(def, &name);
        let id = if args.is_empty() {
            self.types.intern_object(def)
        } else {
            self.types.intern_instance(def, args)
        };
        TypeRef::value(id)
    }

    /// The template type of a type definition (`Box[T]` with `T` as `Param`).
    pub(crate) fn template_of(&mut self, def: DefId) -> TypeRef {
        let args = self.abstract_params(&self.scope_of(def));
        self.type_of_def(def, args)
    }

    /// The definition and arguments behind an object/enum type.
    pub(crate) fn type_parts(&self, id: TypeId) -> Option<(DefId, Vec<TypeRef>)> {
        match self.types.kind(id) {
            TypeKind::Object(def) => Some((*def, Vec::new())),
            TypeKind::Instance { base, args } => Some((*base, args.clone())),
            _ => None,
        }
    }

    /// Makes sure a concrete type (and everything it contains) has a layout
    /// and its hooks. A by-value cycle is `E053`. A definition laid out inside
    /// itself past [`MAX_RECURSION`] times (a generic type that keeps growing),
    /// or types nested past [`MAX_TYPE_NESTING`], is `E051`; once a definition
    /// recursed too deep, a later layout of it inside itself fails with that
    /// error, so a type that grows in two fields stops in linear time.
    ///
    /// A function or array type is walked once, like an object
    /// ([`TypeLayouts::ensured`]), so one nested `n` deep whose text doubles at
    /// each level (`function (T, T)` again and again) costs `n` steps, not
    /// `2^n`.
    pub(crate) fn ensure_type(&mut self, ty: TypeRef, span: Span) -> Result<(), ErrorGuaranteed> {
        self.ensure(ty, span, true)
    }

    /// [`Checker::ensure_type`]; with `defer`, what is no part of a type being
    /// laid out (what a `ref` in it points at, a function takes or a format is
    /// written with) waits for that type ([`TypeLayouts::deferred_refs`]).
    fn ensure(&mut self, ty: TypeRef, span: Span, defer: bool) -> Result<(), ErrorGuaranteed> {
        let waits = defer && !self.layouts.type_stack.is_empty();
        let kind = self.types.kind(ty.id).clone();
        let is_apart = match kind {
            TypeKind::Func { .. } | TypeKind::FormatArgs { .. } => true,
            TypeKind::Array { .. } => ty.is_ref,
            _ => false,
        };
        if waits && is_apart {
            self.layouts.deferred_refs.push(DeferredType::new(ty, span));
            return Ok(());
        }
        match kind {
            TypeKind::Func {
                params,
                returns,
                failures,
                ..
            } => {
                if self.layouts.ensured.contains(&ty.id) {
                    return Ok(());
                }
                for slot in params
                    .iter()
                    .chain(returns.iter())
                    .chain(failures.iter().flatten())
                {
                    self.ensure(*slot, span, defer)?;
                }
                self.layouts.ensured.insert(ty.id);
                Ok(())
            }
            TypeKind::Array { elem, .. } => {
                if self.layouts.ensured.contains(&ty.id) {
                    return Ok(());
                }
                self.ensure(TypeRef::value(elem), span, defer)?;
                // Not remembered when too large: each place that names it
                // is an error (`lay_out_array`).
                self.lay_out_array(ty.id, span)?;
                self.layouts.ensured.insert(ty.id);
                Ok(())
            }
            TypeKind::Vector { .. } => self.check_vector_type(ty.id, span),
            TypeKind::FormatArgs { writer } => self.ensure(TypeRef::value(writer), span, defer),
            TypeKind::Object(_) | TypeKind::Instance { .. } => {
                self.ensure_declared(ty, span, defer)
            }
            _ => Ok(()),
        }
    }

    /// [`Self::ensure`] for a structure or an either.
    fn ensure_declared(
        &mut self,
        ty: TypeRef,
        span: Span,
        defer: bool,
    ) -> Result<(), ErrorGuaranteed> {
        let waits = defer && !self.layouts.type_stack.is_empty();
        match self.layouts.type_states.get(&ty.id) {
            Some(TypeState::Done) => return Ok(()),
            // Its own error, whichever of the two was looked at first.
            Some(TypeState::Failed) if waits && ty.is_ref => return Ok(()),
            // Reported when its layout first failed, maybe held by a failed
            // instance until the end of the check.
            Some(TypeState::Failed) => {
                return Err(
                    match self.generics.failures.first().and_then(Failure::held) {
                        Some(held) => ErrorGuaranteed::held(held),
                        None => self.diags.already_reported(),
                    },
                );
            }
            Some(TypeState::Active) if ty.is_ref => return Ok(()),
            // Laid out once the type being laid out is.
            None if waits && ty.is_ref => {
                self.layouts.deferred_refs.push(DeferredType::new(ty, span));
                return Ok(());
            }
            Some(TypeState::Active) => {
                return Err(self.holds_itself(ty.id, span));
            }
            None => {}
        }
        let Some((def, args)) = self.type_parts(ty.id) else {
            return Ok(());
        };
        let count = self.layouts.type_counts.get(&def).copied().unwrap_or(0) + 1;
        if count > 1 && self.layouts.type_recursion_limited.contains(&def) {
            // The descent this definition started already reported `E051`.
            if let Some(error) = self.work.recursion_error {
                self.layouts.type_states.insert(ty.id, TypeState::Failed);
                return Err(error);
            }
        }
        if count > MAX_RECURSION || self.layouts.type_stack.len() >= MAX_TYPE_NESTING {
            self.layouts.type_states.insert(ty.id, TypeState::Failed);
            let error = self.type_depth_error(def, ty.id, span);
            if count > MAX_RECURSION {
                self.layouts.type_recursion_limited.insert(def);
                self.work.recursion_error.get_or_insert(error);
            }
            return Err(error);
        }
        let nest_root = !defer || self.layouts.type_stack.is_empty();
        self.layouts.type_states.insert(ty.id, TypeState::Active);
        self.layouts.type_stack.push(ty.id);
        self.layouts.type_counts.insert(def, count);
        let mark = self.layouts.deferred_refs.len();
        let named_at = self.layouts.named_at;
        if nest_root {
            self.layouts.named_at = Some(span);
        }
        let laid_out = self.lay_out_active(ty, def, &args, span);
        // A `ref`'s referent never shapes this layout, so it is laid out
        // after the whole by-value nest holding the `ref`: laying it out
        // inside would find that nest's field types unfinished (`Holder {
        // a: Optional[NodeRef] }` laying out `Node`, whose
        // `Optional[NodeRef]` is still `Active`) and call them a cycle.
        // The nest's outermost type (`nest_root`) stays on the stack
        // meanwhile, so a type that grows through a `ref` still meets
        // `MAX_RECURSION`. A referent's own error is its own: this type's
        // layout stands.
        if nest_root {
            let deferred = self.layouts.deferred_refs.split_off(mark);
            for DeferredType { ty, span, syntax } in deferred {
                let _ = match syntax {
                    Some(syntax) => self.ensure_written(ty, &syntax, false),
                    None => self.ensure(ty, span, false),
                };
            }
        }
        self.layouts.named_at = named_at;
        self.layouts.type_stack.pop();
        self.layouts.type_counts.insert(def, count - 1);
        self.decide_hooks();
        laid_out
    }

    /// Lays out `ty` (of `def[args]`), which is on the stack and
    /// `Active`, and marks it `Done` or `Failed`.
    fn lay_out_active(
        &mut self,
        ty: TypeRef,
        def: DefId,
        args: &[TypeRef],
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        let env = self.env_of(def, args.to_vec(), None);
        let layout = self.with_env(env, |c| c.compute_layout(def));
        let Ok((layout, spans)) = layout else {
            // `compute_layout` reported it.
            self.layouts.type_states.insert(ty.id, TypeState::Failed);
            return Err(self.diags.already_reported());
        };
        if let Err(error) = self.no_scoped_slots(def, args, &layout, &spans, span) {
            self.layouts.type_states.insert(ty.id, TypeState::Failed);
            return Err(error);
        }
        if let Err(error) = self.lay_out_type(ty.id, &layout, &spans) {
            self.layouts.type_states.insert(ty.id, TypeState::Failed);
            return Err(error);
        }
        if matches!(layout, Layout::Union { .. }) && !self.types.contains_param(ty.id) {
            self.layouts.unions.push((ty.id, def));
        }
        self.out.layouts.insert(ty.id, layout);
        self.layouts.type_states.insert(ty.id, TypeState::Done);
        if !args.is_empty() {
            self.register_instance_hooks(def, args, span);
        }
        self.note_exclusive(ty);
        Ok(())
    }

    /// The definition behind an object/enum type.
    fn type_def(&self, id: TypeId) -> Option<DefId> {
        match self.types.kind(id) {
            TypeKind::Object(def) | TypeKind::Instance { base: def, .. } => Some(*def),
            _ => None,
        }
    }

    /// The layout `E051` for `ty` (of definition `def`), met at `span`
    /// while the types on [`TypeLayouts::type_stack`] are laid out: `def` would
    /// appear past [`MAX_RECURSION`] times among them, or they would nest
    /// past [`MAX_TYPE_NESTING`].
    fn type_depth_error(&mut self, def: DefId, ty: TypeId, span: Span) -> ErrorGuaranteed {
        let mut chain = self.layouts.type_stack.clone();
        chain.push(ty);
        let shown = |id: TypeId| self.show_id(id);
        let chain_note = format!(
            "instantiation chain: {}",
            elide_chain(chain.len(), |index| shown(chain[index]))
        );
        let name = self.res.def(def).name.clone();
        let recursive = self.layouts.type_counts.get(&def).copied().unwrap_or(0) >= MAX_RECURSION;
        if !recursive {
            return self.diags.emit(
                Diagnostic::error(codes::E051, "types nest too deeply to lay out")
                    .label(span, true, format!("`{name}` is nested here"))
                    .note(chain_note)
                    .note(format!(
                        "a type's fields may nest types at most {MAX_TYPE_NESTING} deep"
                    )),
            );
        }
        let mut diagnostic = Diagnostic::error(
            codes::E051,
            "generic instantiation is too deep (possible infinite recursion)",
        )
        .label(span, true, "instantiated here")
        .note(chain_note);
        let mut repeats = chain
            .iter()
            .filter(|laid| self.type_def(**laid) == Some(def))
            .filter_map(|laid| Some((*laid, self.type_parts(*laid)?.1)));
        if let (Some((first, from)), Some((second, to))) = (repeats.next(), repeats.next()) {
            if self.grew(&from, &to) {
                diagnostic = diagnostic.note(format!(
                    "the type arguments grow each time: {} -> {}",
                    shown(first),
                    shown(second)
                ));
            }
        }
        self.diags.emit(diagnostic.note(format!(
            "a type may contain itself at most {MAX_RECURSION} times, and `{name}` would contain itself once more"
        )))
    }

    /// `ty`, named at `span`, is being laid out: it contains itself
    /// (`E053`), or the length of an array in it needs its size.
    fn holds_itself(&mut self, ty: TypeId, span: Span) -> ErrorGuaranteed {
        let name = self.show_id(ty);
        if !self.layouts.type_stack.contains(&ty) {
            return self.length_cycle(&name, span);
        }
        self.diags.emit(
            Diagnostic::error(codes::E053, format!("`{name}` contains itself by value"))
                .label(
                    span,
                    true,
                    "this field would make the type infinitely large",
                )
                .help("store it behind a `ref` instead"),
        )
    }

    /// Resolves a type's fields (or variants) in its own environment.
    /// Returns the layout with where each of its [`Layout::slots`] is
    /// declared (an enum's tag at the enum).
    fn compute_layout(&mut self, def: DefId) -> Result<(Layout, Vec<Span>), ErrorGuaranteed> {
        let slots = self.res.def(def).slots().to_vec();
        let mut failed = false;
        if self.res.def(def).is_tagless() {
            return self.union_layout(def, &slots);
        }
        if matches!(self.res.def(def).kind, DefKind::Enum { .. }) {
            let mut variants = Vec::with_capacity(slots.len());
            let mut spans = vec![self.res.def(def).name_span];
            for slot in slots {
                let variant = self.res.def(slot);
                let name = variant.name.clone();
                let span = variant.span;
                let payload = match &variant.kind {
                    DefKind::Variant {
                        payload: Some(ty), ..
                    } => {
                        let ty = ty.clone();
                        let (resolved, written) = self.slot_type(&ty, failed);
                        failed |= resolved.is_error();
                        self.stored_ref(written, &ty, Holder::Payload { name: &name });
                        spans.push(span);
                        Some(resolved)
                    }
                    _ => None,
                };
                variants.push((name, payload));
            }
            let tags = self.either_tags(def, variants.len());
            // `resolve_type` reported each failed payload, and
            // `either_tags` each bad tag.
            return match tags {
                Some(tags) if !failed => Ok((
                    Layout::Enum {
                        variants,
                        tag: tags.container,
                        tag_type: tags.tag_type,
                        numbers: tags.numbers,
                    },
                    spans,
                )),
                _ => Err(self.diags.already_reported()),
            };
        }
        let mut fields = Vec::with_capacity(slots.len());
        let mut spans = Vec::with_capacity(slots.len());
        // A scoped structure is a view: its fields may be readonly.
        let scoped = self.res.def(def).is_scoped();
        for slot in slots {
            let field = self.res.def(slot);
            let name = field.name.clone();
            let span = field.span;
            let DefKind::Field(ty) = &field.kind else {
                continue;
            };
            let ty = ty.clone();
            let (resolved, written) = match (scoped, failed) {
                (true, false) => {
                    let resolved = self.resolve_slot_type(&ty);
                    (resolved, resolved)
                }
                (true, true) => (TypeRef::ERROR, self.resolve_slot_syntax(&ty)),
                (false, _) => self.slot_type(&ty, failed),
            };
            failed |= resolved.is_error();
            if !scoped {
                self.stored_ref(
                    written,
                    &ty,
                    Holder::Field {
                        owner: def,
                        name: &name,
                    },
                );
            }
            fields.push((name, resolved));
            spans.push(span);
        }
        // `resolve_type` reported each failed field.
        if failed {
            Err(self.diags.already_reported())
        } else {
            Ok((Layout::Object { fields }, spans))
        }
    }

    /// The layout of the `tagless either` `def`: every variant's payload,
    /// overlaid. A variant with no payload is `E088`: a union member is
    /// some bytes.
    fn union_layout(
        &mut self,
        def: DefId,
        slots: &[DefId],
    ) -> Result<(Layout, Vec<Span>), ErrorGuaranteed> {
        let mut failed = false;
        let mut variants = Vec::with_capacity(slots.len());
        let mut spans = Vec::with_capacity(slots.len());
        for &slot in slots {
            let variant = self.res.def(slot);
            let name = variant.name.clone();
            let span = variant.span;
            let DefKind::Variant { payload, .. } = &variant.kind else {
                continue;
            };
            let Some(ty) = payload.clone() else {
                self.missing_payload(def, slot);
                failed = true;
                continue;
            };
            let (resolved, written) = self.slot_type(&ty, failed);
            failed |= resolved.is_error();
            self.stored_ref(written, &ty, Holder::Payload { name: &name });
            variants.push((name, resolved));
            spans.push(span);
        }
        // `resolve_type` reported each failed payload, and the loop each
        // missing one.
        if failed {
            Err(self.diags.already_reported())
        } else {
            Ok((Layout::Union { variants }, spans))
        }
    }

    /// `E088` for the variant `slot` of the `tagless either` `def`, which has
    /// no payload. Reported once, whatever instances there are.
    fn missing_payload(&mut self, def: DefId, slot: DefId) {
        if !self.layouts.failed_variants.insert(slot) {
            return;
        }
        let (either, variant) = (self.res.def(def), self.res.def(slot));
        let (either, name) = (either.name.clone(), variant.name.clone());
        let message = format!("variant `{name}` of the `tagless either` `{either}` has no payload");
        self.diags.report_now(
            Diagnostic::error(codes::E088, message)
                .label(variant.name_span, true, "no payload")
                .help(format!("give it a type: `{name}: Type`"))
                .note("a tagless either has no tag, so a variant is only its payload's bytes"),
        );
    }

    /// A field or payload type of a layout being computed. Once a slot
    /// failed, the layout fails, so the later slots are only resolved
    /// (their names checked and reported), not laid out: laying them out
    /// could only add errors that follow from the first, such as a growing
    /// type meeting itself again at every level (`W[T]` holding a
    /// `W[W[T]]` that holds a `W[T]`). Returns the slot's type, and what is
    /// written there, which is the same for every instance.
    fn slot_type(&mut self, ty: &AstType, failed: bool) -> (TypeRef, TypeRef) {
        if failed {
            return (TypeRef::ERROR, self.resolve_syntax(ty));
        }
        self.resolve_written(ty)
    }

    /// [`Self::resolve_type`], and what is written at `ty`: that is known where
    /// it cannot be laid out, and may be wrong on its own.
    pub(crate) fn resolve_written(&mut self, ty: &AstType) -> (TypeRef, TypeRef) {
        let written = self.resolve_syntax(ty);
        (self.instantiate_syntax(written, ty), written)
    }

    /// The smallest bit container holding the tag number `largest`.
    pub(crate) fn tag_type(largest: u64) -> TypeId {
        match largest {
            0..=0xFF => Builtin::Bit8,
            0x100..=0xFFFF => Builtin::Bit16,
            0x1_0000..=0xFFFF_FFFF => Builtin::Bit32,
            _ => Builtin::Bit64,
        }
        .id()
    }

    /// Instantiates and registers every member hook of `def[args]`. Glue
    /// calls the RAII hooks wherever the type drops or copies, so their
    /// bodies are queued now; every other hook is parked until used
    /// ([`Checker::use_hook`]), so one that fails for these arguments is an
    /// error only where it is used with them.
    fn register_instance_hooks(&mut self, def: DefId, args: &[TypeRef], span: Span) {
        for hook in self.res.def(def).hooks().to_vec() {
            let key = FuncKey {
                def: hook,
                args: args.to_vec(),
            };
            if self.res.def(hook).condition.is_some() {
                self.register_conditional(key, span);
                continue;
            }
            let raii = is_raii_hook(&self.res.def(hook).name);
            let registered = if raii && self.checks_glue() {
                self.request(key.clone(), span)
            } else {
                self.park(key.clone(), span)
            };
            if let Ok(sig) = registered {
                self.add_hook(&key, sig);
            }
        }
    }

    /// Checks every non-generic type declaration (layouts, variant tokens),
    /// except the generated `@builtin` ones.
    pub(crate) fn check_types(&mut self) {
        for id in self.checked_ids() {
            let def = self.res.def(id);
            self.lay_out_value_types(id);
            match &def.kind {
                DefKind::Variant { .. } => {
                    let span = def.name_span;
                    self.record_semantic(span, SemanticKind::Variant);
                }
                // `@builtin`'s generated types are laid out on first use, so
                // they stay out of programs that never name them.
                DefKind::Object { .. } | DefKind::Enum { .. } if self.is_builtin(id) => {}
                // Laid out like a type of its own, so an unused alias of a
                // type too large (`E067`) is still reported.
                DefKind::Alias(_) => {
                    let span = def.span;
                    let is_generic = !def.generic_params.is_empty();
                    let ty = self.alias_type(id, def.name_span);
                    if !ty.is_error() && !is_generic {
                        let env = self.env_of(id, Vec::new(), None);
                        let _ = self.with_env(env, |c| c.ensure_type(ty, span));
                    }
                }
                DefKind::Object { .. } | DefKind::Enum { .. } if def.generic_params.is_empty() => {
                    let span = def.span;
                    let ty = self.type_of_def(id, Vec::new());
                    let env = self.env_of(id, Vec::new(), None);
                    let _ = self.with_env(env, |c| c.ensure_type(ty, span));
                }
                DefKind::Object { .. } | DefKind::Enum { .. } => {
                    // Templates: resolve field syntax once so unknown names
                    // are reported even when the type is never instantiated.
                    // A scoped structure's fields may be readonly.
                    let env = self.env_of(id, Vec::new(), None);
                    let slots = def.slots().to_vec();
                    let scoped = def.is_scoped();
                    self.with_env(env, |c| {
                        for slot in slots {
                            match &c.res.def(slot).kind {
                                DefKind::Field(ty) if scoped => {
                                    let ty = ty.clone();
                                    let _ = c.resolve_slot_syntax(&ty);
                                }
                                DefKind::Field(ty) => {
                                    let ty = ty.clone();
                                    let name = c.res.def(slot).name.clone();
                                    let resolved = c.resolve_syntax(&ty);
                                    let holder = Holder::Field {
                                        owner: id,
                                        name: &name,
                                    };
                                    c.stored_ref(resolved, &ty, holder);
                                }
                                DefKind::Variant {
                                    payload: Some(ty), ..
                                } => {
                                    let ty = ty.clone();
                                    let name = c.res.def(slot).name.clone();
                                    let resolved = c.resolve_syntax(&ty);
                                    c.stored_ref(resolved, &ty, Holder::Payload { name: &name });
                                }
                                DefKind::Variant { .. } if def.is_tagless() => {
                                    c.missing_payload(id, slot);
                                }
                                _ => {}
                            }
                        }
                        if matches!(def.kind, DefKind::Enum { .. }) && !def.is_tagless() {
                            let _ = c.either_tags(id, def.slots().len());
                        }
                    });
                }
                _ => {}
            }
        }
    }

    /// Binds each concrete type's RAII hooks for lowering.
    pub(crate) fn finish_type_hooks(&mut self) {
        let types: Vec<TypeId> = self.out.layouts.keys().copied().collect();
        for ty in types {
            let hooks = TypeHooks {
                drop: self.raii_hook("@on_drop", ty),
                copy: self.raii_hook("@on_copy", ty),
                override_: self.raii_hook("@on_override", ty),
            };
            if hooks.drop.is_some() || hooks.copy.is_some() || hooks.override_.is_some() {
                self.out.hooks.insert(ty, hooks);
            }
        }
    }

    /// The RAII hook `name` whose first parameter is `ref ty`.
    pub(crate) fn raii_hook(&self, name: &str, ty: TypeId) -> Option<FuncKey> {
        let mut hooks = self.decls.hooks.taking(name, 0, ty);
        let hook = hooks.find(|hook| hook.sig.params[0].is_ref)?;
        Some(hook.key.clone())
    }

    /// The fields of an object type: `(name, type)`, or a `tagless
    /// either`'s payloads, which read as fields.
    pub(crate) fn fields_of(&self, ty: TypeId) -> Option<Vec<(String, TypeRef)>> {
        match self.out.layouts.get(&ty)? {
            Layout::Object { fields } | Layout::Union { variants: fields } => Some(fields.clone()),
            Layout::Enum { .. } => None,
        }
    }

    /// Whether `ty` is a `tagless either`.
    pub(crate) fn is_union(&self, ty: TypeId) -> bool {
        matches!(self.out.layouts.get(&ty), Some(Layout::Union { .. }))
    }

    /// Whether `field` is a field of the structure `ty` is built from,
    /// laid out or not.
    pub(crate) fn is_field_member(&self, ty: TypeId, field: &str) -> bool {
        self.type_parts(ty)
            .and_then(|(def, _)| self.res.member(def, field))
            .is_some_and(|member| matches!(self.res.def(member).kind, DefKind::Field(_)))
    }

    /// The variants of the either `ty` no pattern names; `None` when it is
    /// no either.
    pub(crate) fn missing_variants<'p>(
        &self,
        ty: TypeId,
        patterns: impl Iterator<Item = &'p HirPattern>,
    ) -> Option<Vec<String>> {
        let variants = self.variants_of(ty)?;
        let named: HashSet<usize> = patterns
            .filter_map(|pattern| match pattern {
                HirPattern::Variant(index) => Some(*index as usize),
                _ => None,
            })
            .collect();
        let missing = variants.into_iter().enumerate();
        let missing = missing.filter(|(index, _)| !named.contains(index));
        Some(missing.map(|(_, (name, _))| name).collect())
    }

    /// The variants of an enum type (a `tagless either`'s builds them, but
    /// never matches them).
    pub(crate) fn variants_of(&self, ty: TypeId) -> Option<Vec<(String, Option<TypeRef>)>> {
        match self.out.layouts.get(&ty)? {
            Layout::Enum { variants, .. } => Some(variants.clone()),
            Layout::Union { variants } => Some(
                variants
                    .iter()
                    .map(|(name, payload)| (name.clone(), Some(*payload)))
                    .collect(),
            ),
            Layout::Object { .. } => None,
        }
    }
}

/// Joins the `len` chain frames `frame` writes with `->`, eliding the
/// middle past five frames (only the shown ones are written).
pub(crate) fn elide_chain(len: usize, frame: impl Fn(usize) -> String) -> String {
    if len > 5 {
        let head = [frame(0), frame(1)].join(" -> ");
        let tail = [frame(len - 2), frame(len - 1)].join(" -> ");
        format!("{head} -> ... -> {tail} ({len} frames)")
    } else {
        (0..len).map(frame).collect::<Vec<_>>().join(" -> ")
    }
}
