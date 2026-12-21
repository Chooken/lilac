//! Rule 1 of the memory-safety plan (`docs/memory-safety-plan.md`): a
//! reference lives where a scoped value lives. An ordinary structure's
//! field, an either's payload and a global hold no `ref` (`E072`), since
//! it could outlive what it points at; `unsafe ref T` is how code that
//! manages memory itself stores a pointer. `ref unknown` and function
//! references are never checked, and `readonly`/`lent` there are already
//! `E082`/`E084`.

use lilac_ast::Type as AstType;
use lilac_error::{codes, Diagnostic};
use lilac_resolve::DefId;
use lilac_span::Span;
use lilac_ty::TypeRef;

use crate::Checker;

/// What holds a stored `ref`.
#[derive(Clone, Copy)]
pub(crate) enum Holder<'n> {
    /// The field `name` of the ordinary structure `owner`.
    Field { owner: DefId, name: &'n str },
    /// The payload of the variant `name`.
    Payload { name: &'n str },
    /// The global `name`.
    Global { name: &'n str },
}

impl Checker<'_> {
    /// `E072` when `ty`, resolved from `syntax`, is a `ref` that `holder`
    /// would keep. Reported once per declaration, whatever instance of a
    /// generic type meets it first.
    pub(crate) fn stored_ref(&mut self, ty: TypeRef, syntax: &AstType, holder: Holder<'_>) {
        if ty.is_error()
            || !ty.is_ref
            || syntax.is_unsafe
            || ty.is_readonly
            || ty.is_lent
            || syntax.is_readonly
            || syntax.is_lent
            || self.types.is_opaque_ref(ty)
            || !self.layouts.stored_refs.insert(syntax.span)
        {
            return;
        }
        let target = self.show(TypeRef::value(ty.id));
        let (message, label) = match holder {
            Holder::Field { .. } => (
                "an ordinary structure cannot hold a `ref`",
                format!("a `ref` here could outlive the `{target}`"),
            ),
            Holder::Payload { .. } => (
                "an either's payload cannot be a `ref`",
                format!("a `ref` here could outlive the `{target}`"),
            ),
            Holder::Global { .. } => (
                "a global cannot hold a `ref`",
                format!("a `ref` here could outlive the `{target}`"),
            ),
        };
        let mut diagnostic =
            Diagnostic::error(codes::E072, message).label(syntax.span, true, label);
        match holder {
            Holder::Field { owner, name } => {
                let owner = self.res.def(owner).name.clone();
                diagnostic = diagnostic
                    .help(format!(
                        "if a `{owner}` only lives while its `{target}` does, write \
                         `{owner}: scoped structure` (it then lives in locals and parameters)"
                    ))
                    .help(format!(
                        "to own the value, hold it: `{name}: {target}`, or share it: \
                         `{name}: Shared[{target}]`"
                    ));
            }
            Holder::Payload { name } | Holder::Global { name } => {
                diagnostic = diagnostic.help(format!(
                    "to own the value, hold it: `{name}: {target}`, or share it: \
                     `{name}: Shared[{target}]`"
                ));
            }
        }
        let at = Span::new(syntax.span.lo.0, syntax.span.lo.0, syntax.span.file);
        diagnostic = diagnostic.fix(
            at,
            "unsafe ",
            format!(
                "code that manages memory itself writes `unsafe ref {target}`, which the \
                 compiler does not check"
            ),
        );
        self.diags.report_now(diagnostic);
    }
}
