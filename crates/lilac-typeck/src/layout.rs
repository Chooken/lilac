//! Sizes: every concrete object, enum and array type is laid out by
//! `lilac-layout` for the target when it is first built (`ensure_type`): an
//! object as a C struct, an enum as a tagged union (its tag, then one union
//! of every payload), an array as a C array. One larger than the target allows is `E067`, at the field or array length
//! where it crossed the limit. Templates are never laid out: a size is only
//! known for concrete types.

use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::Layout;
use lilac_layout::{Part, SizeAlign, TooLarge};
use lilac_span::Span;
use lilac_target::Scalar;
use lilac_ty::{TypeId, TypeKind, TypeRef};

use crate::lengths::is_array_length;
use crate::{Checker, Requirement};

impl Checker<'_> {
    /// Lays out the object or enum `id`, whose slots ([`Layout::slots`]) are
    /// all laid out already; `spans[i]` is where slot `i` is declared.
    pub(crate) fn lay_out_type(
        &mut self,
        id: TypeId,
        layout: &Layout,
        spans: &[Span],
    ) -> Result<(), ErrorGuaranteed> {
        // A template instance (`Box[T]`) has no size until `T` is known.
        if self.types.contains_param(id) {
            return Ok(());
        }
        let parts: Vec<SizeAlign> = layout
            .slots()
            .iter()
            .map(|(_, ty)| self.size_of_laid_out(*ty))
            .collect();
        // An enum's slots are its tag, then each payload: the parts of its
        // tagged union, in the order `tagged_layout` numbers them.
        let (placed, part) = match layout {
            Layout::Object { .. } => (
                lilac_layout::struct_layout(&self.options.target, &parts),
                "field",
            ),
            Layout::Enum { tag, .. } => {
                let Some(tag) = self.tag_scalar(*tag) else {
                    lilac_error::bug!(
                        Span::dummy(),
                        "the tag of `{}` is no integer",
                        self.show_id(id)
                    );
                };
                (
                    lilac_layout::tagged_layout(&self.options.target, tag, &parts[1..]),
                    "variant",
                )
            }
            Layout::Union { .. } => (
                lilac_layout::union_layout(&self.options.target, &parts),
                "variant",
            ),
        };
        match placed {
            Ok(placed) => {
                self.layouts.sizes.insert(id, placed.size_align());
                Ok(())
            }
            Err(too_large) => {
                let index = match too_large.part {
                    Part::Field(index) => index,
                    // A struct or tagged union crosses the limit at a part,
                    // never a length.
                    Part::Length => 0,
                };
                let span = spans.get(index).copied().unwrap_or_else(Span::dummy);
                let name = self.show_id(id);
                Err(self.too_large(
                    id,
                    too_large,
                    span,
                    format!("this {part} brings `{name}` to {} bytes", too_large.size),
                ))
            }
        }
    }

    /// Lays out the array type `id`, whose element is laid out already;
    /// `len_span` is its length, blamed when it crosses the limit.
    pub(crate) fn lay_out_array(
        &mut self,
        id: TypeId,
        len_span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        if self.layouts.sizes.contains_key(&id) || self.types.contains_param(id) {
            return Ok(());
        }
        let TypeKind::Array { elem, len } = *self.types.kind(id) else {
            return Ok(());
        };
        let len = len.known().unwrap_or(0);
        // One that a generic argument says was not checked where it is written.
        if !is_array_length(len.into()) {
            let at = self.layouts.named_at.unwrap_or(len_span);
            let mut diagnostic = Self::bad_length(at);
            if at != len_span {
                diagnostic = diagnostic.label(len_span, false, "the length of this array");
            }
            return Err(self.emit_requirement(diagnostic, Requirement::Size, &[id]));
        }
        self.scoped_place(TypeRef::value(elem), len_span, "an array element")?;
        let elem = self.size_of_laid_out(TypeRef::value(elem));
        match lilac_layout::array_layout(&self.options.target, elem, len) {
            Ok(sized) => {
                self.layouts.sizes.insert(id, sized);
                Ok(())
            }
            // Not remembered: each place that names the array is an error.
            Err(too_large) => Err(self.too_large(
                id,
                too_large,
                len_span,
                format!("this length makes the array {} bytes", too_large.size),
            )),
        }
    }

    /// `E067` for type `id`, through the requirement path so a generic
    /// instance that builds it fails as `E042`.
    fn too_large(
        &mut self,
        id: TypeId,
        too_large: TooLarge,
        span: Span,
        label: String,
    ) -> ErrorGuaranteed {
        let name = self.show_id(id);
        let diagnostic = Diagnostic::error(
            codes::E067,
            format!("type `{name}` is larger than the target allows"),
        )
        .label(span, true, label)
        .note(format!(
            "a structure on `{}` is at most {} bytes",
            self.options.target, too_large.limit
        ));
        self.emit_requirement(diagnostic, Requirement::Size, &[id])
    }

    /// The size and alignment of a type that is laid out (a scalar, a
    /// pointer, or a type [`Self::lay_out_type`] or
    /// [`Self::lay_out_array`] already measured).
    pub(crate) fn size_of_laid_out(&self, ty: TypeRef) -> SizeAlign {
        let scalar = |scalar| SizeAlign::scalar(&self.options.target, scalar);
        if ty.is_ref {
            return scalar(Scalar::Pointer);
        }
        match self.types.kind(ty.id) {
            TypeKind::Bit8 => scalar(Scalar::Bit8),
            TypeKind::Bit16 => scalar(Scalar::Bit16),
            TypeKind::Bit32 => scalar(Scalar::Bit32),
            TypeKind::Bit64 => scalar(Scalar::Bit64),
            TypeKind::FBit16 => scalar(Scalar::Float16),
            TypeKind::FBit32 => scalar(Scalar::Float32),
            TypeKind::FBit64 => scalar(Scalar::Float64),
            TypeKind::FBit128 => scalar(Scalar::Float128),
            // `@bit_native` is `uintptr_t`; a function value is a pointer.
            TypeKind::BitNative | TypeKind::Func { .. } => scalar(Scalar::Pointer),
            TypeKind::ByteBuffer => self.byte_buffer(),
            TypeKind::FormatArgs { .. } => {
                // Its template and its holes (`lilac_ir::builtin_fields`).
                let pointer = scalar(Scalar::Pointer);
                self.builtin_struct(&[pointer, pointer])
            }
            TypeKind::Vector { elem, len } => self.vector_size(*elem, *len),
            TypeKind::Object(_) | TypeKind::Instance { .. } | TypeKind::Array { .. } => {
                match self.layouts.sizes.get(&ty.id) {
                    Some(sized) => *sized,
                    None => lilac_error::bug!(
                        Span::dummy(),
                        "`{}` is used before it is laid out",
                        self.show_id(ty.id)
                    ),
                }
            }
            TypeKind::Unknown
            | TypeKind::Param { .. }
            | TypeKind::Value { .. }
            | TypeKind::Error => {
                lilac_error::bug!(Span::dummy(), "`{}` has no size", self.show_id(ty.id))
            }
        }
    }

    /// The C integer an enum's tag container (`Checker::tag_type`) is.
    fn tag_scalar(&self, tag: TypeId) -> Option<Scalar> {
        match self.types.kind(tag) {
            TypeKind::Bit8 => Some(Scalar::Bit8),
            TypeKind::Bit16 => Some(Scalar::Bit16),
            TypeKind::Bit32 => Some(Scalar::Bit32),
            TypeKind::Bit64 => Some(Scalar::Bit64),
            _ => None,
        }
    }

    /// `@byte_buffer`: a length and a pointer (`lilac_ir::builtin_fields`).
    fn byte_buffer(&self) -> SizeAlign {
        let pointer = SizeAlign::scalar(&self.options.target, Scalar::Pointer);
        self.builtin_struct(&[pointer, pointer])
    }

    /// A builtin aggregate's C struct; always far below any limit.
    fn builtin_struct(&self, parts: &[SizeAlign]) -> SizeAlign {
        match lilac_layout::struct_layout(&self.options.target, parts) {
            Ok(placed) => placed.size_align(),
            Err(too_large) => lilac_error::bug!(Span::dummy(), "a builtin aggregate: {too_large}"),
        }
    }
}
