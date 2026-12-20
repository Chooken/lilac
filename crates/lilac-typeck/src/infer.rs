//! Generic arguments a call leaves out: `largest(numbers)` for
//! `largest[Int](numbers)`.
//!
//! Each parameter's declared type is matched with its argument's, left to
//! right, with no conversions ([`lilac_ty::Types::unify`]). An argument
//! that has no type of its own ([`waits`]: a literal, a tag) is checked
//! after the others, once the parameters its slot names are known.

use lilac_ast::{Expr, MatchArmBody, Stmt};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::HirExpr;
use lilac_resolve::DefId;
use lilac_span::Span;
use lilac_ty::TypeRef;

use crate::body::FnCx;
use crate::expr::takes_expected_type;
use crate::Checker;

/// Whether `arg` takes its type from where it is used, so it says nothing
/// about the parameter it is given to.
fn waits(arg: &Expr) -> bool {
    match arg {
        Expr::FString { .. } => true,
        Expr::IfValue { then, els, .. } => waits(then) && waits(els),
        Expr::MatchValue { arms, els, .. } => {
            let arm_waits = |body: &MatchArmBody| {
                let MatchArmBody::Inline(stmt) = body else {
                    return false;
                };
                matches!(&**stmt, Stmt::ExprStmt(value) if waits(value))
            };
            arms.iter().all(|arm| arm_waits(&arm.body)) && els.as_deref().is_none_or(waits)
        }
        _ => takes_expected_type(arg),
    }
}

/// The generic arguments of one call, as they are found.
struct Found {
    /// Each parameter's type, the owning type's first.
    known: Vec<Option<TypeRef>>,
    /// The argument each was found in (none for the owning type's).
    from: Vec<Option<Span>>,
    /// How many are the owning type's.
    owned: usize,
}

impl Checker<'_> {
    /// The generic arguments of a call of `def` written without any, after
    /// the `type_args` of the type it is in, with its `args` checked. Its
    /// first `skip` parameters are the receiver's.
    ///
    /// A parameter no argument gives a type is `E044`; an argument that
    /// gives one another type than an earlier argument did is `E010`.
    pub(crate) fn infer_arguments(
        &mut self,
        fcx: &mut FnCx,
        def: DefId,
        type_args: &[TypeRef],
        args: &[Expr],
        span: Span,
        skip: usize,
    ) -> Result<(Vec<TypeRef>, Vec<HirExpr>), ErrorGuaranteed> {
        let template = self.sig_of(def);
        let template = self.callee(fcx, args, template)?;
        let params = template.params.get(skip..).unwrap_or_default().to_vec();
        if let Err(error) = self.arity(params.len(), args.len(), span) {
            return Err(self.callee_failed(fcx, args, error));
        }
        let count = type_args.len() + self.res.def(def).generic_params.len();
        let mut found = Found {
            known: type_args.iter().copied().map(Some).collect(),
            from: vec![None; count],
            owned: type_args.len(),
        };
        found.known.resize(count, None);

        let mut values: Vec<Option<HirExpr>> = vec![None; args.len()];
        let mut failed = false;
        for ((arg, param), value) in args.iter().zip(&params).zip(&mut values) {
            let expected = self.known_type(*param, &found);
            let waiting = waits(arg);
            if waiting && expected.is_none() {
                continue;
            }
            let checked = self.check_expr(fcx, arg, expected.map(|ty| ty.id));
            failed |= checked.ty.is_error();
            if !waiting && !checked.ty.is_error() {
                failed |= self.learn(def, *param, &checked, &mut found).is_err();
            }
            *value = Some(checked);
        }
        let mut left = Vec::new();
        for ((arg, param), value) in args.iter().zip(&params).zip(&mut values) {
            if value.is_some() {
                continue;
            }
            let Some(expected) = self.known_type(*param, &found) else {
                left.push(arg.clone());
                continue;
            };
            let checked = self.check_expr(fcx, arg, Some(expected.id));
            failed |= checked.ty.is_error();
            *value = Some(checked);
        }
        if failed {
            // The argument, or `learn`, reported it.
            return Err(self.callee_failed(fcx, &left, self.diags.already_reported()));
        }
        let known: Option<Vec<TypeRef>> = found.known.iter().copied().collect();
        let Some(known) = known else {
            let error = self.not_inferred(def, span, &params, args, &values, &found);
            return Err(self.callee_failed(fcx, &left, error));
        };
        Ok((known, values.into_iter().flatten().collect()))
    }

    /// `param` at the arguments `found` so far; none while it names one
    /// that is not.
    fn known_type(&mut self, param: TypeRef, found: &Found) -> Option<TypeRef> {
        let named = self.types.params_of(param.id);
        if named
            .iter()
            .any(|&index| found.known.get(index).is_none_or(Option::is_none))
        {
            return None;
        }
        let args: Vec<TypeRef> = found
            .known
            .iter()
            .map(|known| known.unwrap_or(TypeRef::ERROR))
            .collect();
        Some(self.types.substitute(param, &args))
    }

    /// Takes what `value`, given to the parameter declared `param`, says
    /// about the generic arguments.
    fn learn(
        &mut self,
        def: DefId,
        param: TypeRef,
        value: &HirExpr,
        found: &mut Found,
    ) -> Result<(), ErrorGuaranteed> {
        let conflict = self.types.unify(param.id, value.ty.id, &mut found.known);
        let own = found.known.iter().zip(&mut found.from).skip(found.owned);
        for (known, from) in own {
            if known.is_some() && from.is_none() {
                *from = Some(value.span);
            }
        }
        // The owning type's arguments were not found here: the mismatch
        // is reported against the parameter's type.
        let Some((index, other)) = conflict else {
            return Ok(());
        };
        let (Some(known), Some(from)) = (found.known[index], found.from[index]) else {
            return Ok(());
        };
        let name = self.res.def(def).generic_params[index - found.owned].clone();
        Err(self.two_answers(&name, (known, from), (other, value.span)))
    }
    /// `E010` for an argument that makes the generic parameter `name`
    /// `other`, where an earlier one made it `known`.
    fn two_answers(
        &mut self,
        name: &str,
        (known, from): (TypeRef, Span),
        (other, at): (TypeRef, Span),
    ) -> ErrorGuaranteed {
        let (first, second) = (self.show(known), self.show(other));
        let diagnostic = Diagnostic::error(
            codes::E010,
            format!("this call makes `{name}` both `{first}` and `{second}`"),
        )
        .label(at, true, format!("`{name}` is `{second}` here"))
        .label(from, false, format!("`{name}` is `{first}` here"))
        .help(format!(
            "nothing is converted to find `{name}`: convert one of them with `as`, or \
             write the call's generic arguments in brackets"
        ));
        self.emit_mismatch(diagnostic, known, other)
    }

    /// `E044` for the first generic parameter of `def` the arguments of the
    /// call at `span` leave unknown.
    fn not_inferred(
        &mut self,
        def: DefId,
        span: Span,
        params: &[TypeRef],
        args: &[Expr],
        values: &[Option<HirExpr>],
        found: &Found,
    ) -> ErrorGuaranteed {
        let function = self.function_name(def);
        let names = self.res.def(def).generic_params.clone();
        let own = &found.known[found.owned..];
        let missing = own.iter().position(Option::is_none).unwrap_or(0);
        let name = &names[missing];
        let written: Vec<String> = names
            .iter()
            .zip(own)
            .map(|(name, known)| known.map_or_else(|| name.clone(), |known| self.show(known)))
            .collect();
        let mut diagnostic = Diagnostic::error(
            codes::E044,
            format!("cannot tell what `{name}` is in this call of `{function}`"),
        );
        let mut involved = Vec::new();
        let names_it = |c: &Self, param: &TypeRef| {
            let mentioned = c.types.params_of(param.id);
            mentioned.contains(&(found.owned + missing))
        };
        for ((param, arg), value) in params.iter().zip(args).zip(values) {
            if !names_it(self, param) {
                continue;
            }
            let shown = self.show(*param);
            let text = match value {
                None => format!("takes its type from `{shown}`, so it does not say"),
                Some(value) if self.types.is_opaque_ref(value.ty) => {
                    let ty = self.show(value.ty);
                    format!("a `{ty}`: a generic argument cannot be a reference")
                }
                Some(value) => {
                    involved.push(value.ty.id);
                    let ty = self.show(value.ty);
                    format!("a `{ty}`, where the function takes a `{shown}`")
                }
            };
            let first = diagnostic.labels.is_empty();
            diagnostic = diagnostic.label(arg.span(), first, text);
        }
        if diagnostic.labels.is_empty() {
            let text = format!("no parameter's type names `{name}`");
            diagnostic = diagnostic.label(span, true, text);
        }
        let written = written.join(", ");
        let diagnostic = diagnostic.help(format!(
            "write the generic arguments, with a type for `{name}`: `{function}[{written}](…)`"
        ));
        self.emit_involving(diagnostic, &involved)
    }
}
