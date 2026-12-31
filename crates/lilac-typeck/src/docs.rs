//! `@type_doc(T)`, `@field_doc(T, index)` and `@variant_doc(T, index)`: what
//! the `///` comments of a program say, for a library that shows it to
//! somebody (`docs/command-line-plan.md`).
//!
//! Each is a constant, so only what a program asks for is in it. They make a
//! comment part of the program that reads it, which is noted in
//! [`Checker::reads_docs`]: a compile that starts from the last one
//! (`recheck.rs`) then has to look at comments too. A field is counted as
//! `@fields` walks them from the same place, so that a visitor that counts its
//! calls has the right one.

use lilac_ast::Expr;
use lilac_error::ErrorGuaranteed;
use lilac_hir::intrinsics::{Intrinsic, Slot};
use lilac_hir::{HirExpr, HirExprKind};
use lilac_resolve::DefId;
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId};

use crate::body::FnCx;
use crate::build::one_of;
use crate::calls::Called;
use crate::fields::text;
use crate::Checker;

impl Checker<'_> {
    /// One of the three (see the module docs).
    pub(crate) fn check_doc(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        let is_of_type = intrinsic == Intrinsic::TypeDoc;
        let arity = if is_of_type { 1 } else { 2 };
        let arity = self.intrinsic_arity(name, arity, args.len(), span);
        self.callee(fcx, args, arity)?;

        // Both operands are checked, so each reports its own error.
        let ty = self.test_type(fcx, &args[0]);
        let index = args.get(1).map(|index| {
            self.intrinsic_arg(fcx, index, Slot::Builtin(Builtin::BitNative), false, span)
        });
        let ty = ty?;
        if self.types.contains_param(ty.id) {
            let kind = HirExprKind::Unanswered;
            let unanswered = HirExpr::new(Builtin::ByteBuffer.value(), span, kind);
            return Ok(Called::Value(unanswered));
        }
        self.reads_docs = true;

        let Some(index) = index else {
            let def = self.type_parts(ty.id).filter(|_| !ty.is_ref);
            let doc = def.map_or("", |(def, _)| self.doc_of(def));
            return Ok(Called::Value(text(doc, span)));
        };
        let Some(index) = index else {
            // `intrinsic_arg` reported it.
            return Err(self.diags.already_reported());
        };
        let members = if ty.is_ref {
            Vec::new()
        } else {
            self.documented(ty.id, intrinsic == Intrinsic::VariantDoc)
        };
        let docs = members
            .iter()
            .map(|member| member.map_or("", |member| self.doc_of(member)));
        Ok(Called::Value(one_of(index, docs, span)))
    }

    /// The fields of `ty` that `@fields` walks from here, or its variants.
    fn documented(&self, ty: TypeId, are_variants: bool) -> Vec<Option<DefId>> {
        let Some((owner, _)) = self.type_parts(ty).filter(|_| !self.is_union(ty)) else {
            return Vec::new();
        };
        let names: Vec<String> = if are_variants {
            let variants = self.variants_of(ty).unwrap_or_default();
            variants.into_iter().map(|(name, _)| name).collect()
        } else {
            let fields = self.fields_of(ty).unwrap_or_default();
            let names = fields.into_iter().map(|(name, _)| name);
            names.filter(|name| self.sees_field(owner, name)).collect()
        };
        let members = names.iter().map(|name| self.res.member(owner, name));
        members.collect()
    }

    fn doc_of(&self, def: DefId) -> &str {
        let doc = self.res.def(def).doc.as_ref();
        doc.map_or("", |doc| doc.text.as_str())
    }
}
