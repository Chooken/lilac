//! The layout intrinsics: `@layout_count(T)`, `@layout_path(T, i)`,
//! `@layout_offset(T, i)`, `@layout_size(T, i)` and `@layout_scalar(T, i)`
//! read a type's layout flattened to its leaves, so a library can compare a
//! structure with a layout described elsewhere (a shader's buffer element)
//! without a line per field.
//!
//! The walk goes into structures (private fields too, since they take
//! bytes) and arrays (one leaf per element). It stops at the builtin
//! scalars, and at anything else whose bytes it does not split: an
//! `either`, a tagless `either`, a `ref` or another builtin, each one leaf
//! named by its type. The count folds to a literal and the others to a
//! `match` of the index over every leaf, trapping past the last, as the test
//! intrinsics do (`testing.rs`). A template's answer depends on its
//! arguments, so it is `HirExprKind::Unanswered`.

use lilac_ast::Expr;
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::intrinsics::{Intrinsic, Slot};
use lilac_hir::{HirCallee, HirExpr, HirExprKind, HirPattern, HirValueArm, Layout};
use lilac_span::hash::HashMap;
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::body::FnCx;
use crate::calls::Called;
use crate::Checker;

/// The most leaves `@layout_path`, `@layout_offset`, `@layout_size` and
/// `@layout_scalar` list: each is a `match` arm, so a type past it
/// (a long array) is `E083`. `@layout_count` has no limit.
pub(crate) const MAX_LAYOUT_LEAVES: u64 = 65_536;

/// One leaf of a type's layout.
struct Leaf {
    /// Its field path from the start of the type (`axis_y.y.data`,
    /// `colors[2].x`); empty for the type itself.
    path: String,
    /// Its offset in bytes from the start of the type.
    offset: u64,
    /// Its size in bytes.
    size: u64,
    /// Its type as written (`@fbit32`, `ref Node`, `Optional[Int]`).
    scalar: String,
}

impl Checker<'_> {
    /// A layout intrinsic (see the module docs).
    pub(crate) fn check_layout_intrinsic(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        if intrinsic == Intrinsic::LayoutCount {
            self.intrinsic_arity(name, 1, args.len(), span)?;
            let ty = self.layout_type(fcx, &args[0])?;
            let kind = match ty {
                Some(ty) => HirExprKind::Int(self.leaf_count(ty, &mut HashMap::default())),
                None => HirExprKind::Unanswered,
            };
            return Ok(Called::Value(HirExpr::new(
                Builtin::BitNative.value(),
                span,
                kind,
            )));
        }
        let arity = self.intrinsic_arity(name, 2, args.len(), span);
        self.callee(fcx, args, arity)?;
        // Both operands are checked, so each reports its own error.
        let ty = self.layout_type(fcx, &args[0]);
        let index = self.intrinsic_arg(
            fcx,
            &args[1],
            Slot::Builtin(Builtin::BitNative),
            false,
            span,
        );
        let ty = ty?;
        let Some(index) = index else {
            // `intrinsic_arg` reported it.
            return Err(self.diags.already_reported());
        };
        let result = match intrinsic {
            Intrinsic::LayoutPath | Intrinsic::LayoutScalar => Builtin::ByteBuffer.value(),
            _ => Builtin::BitNative.value(),
        };
        let Some(ty) = ty else {
            return Ok(Called::Value(HirExpr::new(
                result,
                span,
                HirExprKind::Unanswered,
            )));
        };
        let count = self.leaf_count(ty, &mut HashMap::default());
        if count > MAX_LAYOUT_LEAVES {
            return Err(self.diags.emit(
                Diagnostic::error(
                    codes::E083,
                    format!("`{}` has too many layout leaves to list", self.show(ty)),
                )
                .label(
                    args[0].span(),
                    true,
                    format!("this type has {count} leaves"),
                )
                .note(format!(
                    "`{name}` lists at most {MAX_LAYOUT_LEAVES}; `@layout_count` has no limit"
                )),
            ));
        }
        let mut leaves = Vec::new();
        self.collect_leaves(ty, String::new(), 0, &mut leaves);
        let arms = leaves
            .into_iter()
            .enumerate()
            .map(|(position, leaf)| {
                let kind = match intrinsic {
                    Intrinsic::LayoutPath => HirExprKind::Str(leaf.path.into_bytes()),
                    Intrinsic::LayoutScalar => HirExprKind::Str(leaf.scalar.into_bytes()),
                    Intrinsic::LayoutOffset => HirExprKind::Int(leaf.offset),
                    _ => HirExprKind::Int(leaf.size),
                };
                HirValueArm {
                    pattern: HirPattern::Int(position as u64),
                    capture: None,
                    moves: false,
                    by_ref: false,
                    value: HirExpr::new(result, span, kind),
                    drops: Vec::new(),
                }
            })
            .collect();
        let trap = HirExpr::new(
            result,
            span,
            HirExprKind::Call {
                callee: HirCallee::Intrinsic(Intrinsic::Trap),
                args: Vec::new(),
                rest: Vec::new(),
            },
        );
        Ok(Called::Value(HirExpr::new(
            result,
            span,
            HirExprKind::Match {
                scrutinee: Box::new(index),
                arms,
                els: Box::new(trap),
            },
        )))
    }

    /// A layout intrinsic's type operand, laid out: `None` when it holds a
    /// generic parameter, so the answer waits for an instance.
    fn layout_type(
        &mut self,
        fcx: &mut FnCx,
        arg: &Expr,
    ) -> Result<Option<TypeRef>, ErrorGuaranteed> {
        let ty = self.size_of_operand(fcx, arg)?;
        if ty.is_error() {
            // `size_of_operand` reported it.
            return Err(self.diags.already_reported());
        }
        if self.types.contains_param(ty.id) {
            return Ok(None);
        }
        if !ty.is_ref && matches!(self.types.kind(ty.id), TypeKind::Unknown) {
            return Err(self.diags.emit(
                Diagnostic::error(codes::E010, "`unknown` has no layout").label(
                    arg.span(),
                    true,
                    "only a `ref unknown` has one",
                ),
            ));
        }
        self.ensure_type(ty, arg.span())?;
        Ok(Some(ty))
    }

    /// How many leaves `ty` has (saturating), memoized per type so a
    /// structure reached by many paths is walked once.
    fn leaf_count(&self, ty: TypeRef, counts: &mut HashMap<TypeId, u64>) -> u64 {
        if ty.is_ref {
            return 1;
        }
        if let Some(&count) = counts.get(&ty.id) {
            return count;
        }
        let count = match self.types.kind(ty.id) {
            TypeKind::Array { elem, len } => {
                let (elem, len) = (*elem, *len);
                self.leaf_count(TypeRef::value(elem), counts)
                    .saturating_mul(len.settled())
            }
            _ => match self.object_fields(ty.id) {
                Some(fields) => fields.iter().fold(0u64, |sum, (_, field)| {
                    sum.saturating_add(self.leaf_count(*field, counts))
                }),
                None => 1,
            },
        };
        counts.insert(ty.id, count);
        count
    }

    /// Appends `ty`'s leaves, `ty` starting at `offset` and reached by
    /// `path`.
    fn collect_leaves(&self, ty: TypeRef, path: String, offset: u64, leaves: &mut Vec<Leaf>) {
        if !ty.is_ref {
            if let TypeKind::Array { elem, len } = *self.types.kind(ty.id) {
                let elem = TypeRef::value(elem);
                let stride = self.size_of_laid_out(elem).size;
                for index in 0..len.settled() {
                    let at = offset + stride * index;
                    self.collect_leaves(elem, format!("{path}[{index}]"), at, leaves);
                }
                return;
            }
            if let Some(fields) = self.object_fields(ty.id) {
                let parts: Vec<_> = fields
                    .iter()
                    .map(|(_, field)| self.size_of_laid_out(*field))
                    .collect();
                let placed = match lilac_layout::struct_layout(&self.options.target, &parts) {
                    Ok(placed) => placed,
                    // `lay_out_type` placed it already.
                    Err(too_large) => lilac_error::bug!(Span::dummy(), "{too_large}"),
                };
                for ((name, field), at) in fields.into_iter().zip(placed.fields) {
                    let path = if path.is_empty() {
                        name
                    } else {
                        format!("{path}.{name}")
                    };
                    self.collect_leaves(field, path, offset + at, leaves);
                }
                return;
            }
        }
        leaves.push(Leaf {
            path,
            offset,
            size: self.size_of_laid_out(ty).size,
            scalar: self.show(ty),
        });
    }

    /// A structure's fields in order, `None` for any other type (an
    /// `either` is a leaf).
    fn object_fields(&self, id: TypeId) -> Option<Vec<(String, TypeRef)>> {
        match self.out.layouts.get(&id)? {
            Layout::Object { fields } => Some(fields.clone()),
            Layout::Enum { .. } | Layout::Union { .. } => None,
        }
    }
}
