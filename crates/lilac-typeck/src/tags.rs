//! Tag numbers: an either's tag type (`either(@bit32) { … }`), each
//! variant's number (`QUIT = 0x100`, else the previous one's plus one, from
//! 0, as in C), and the intrinsics over them: `@tag(value)` reads the number,
//! `@is_tag(T, n)` tests one and `@from_tag(T, n)` builds the payload-less
//! variant that has it.

use lilac_ast::Expr;
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{HirExpr, HirExprKind, Intrinsic, Layout};
use lilac_resolve::DefId;
use lilac_span::hash::HashMap;
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::body::FnCx;
use crate::calls::Called;
use crate::literals::{integer_magnitude, is_float_literal};
use crate::sigs::NEGATE_HOOK;
use crate::{Checker, Requirement};

/// An either's tag: its bit container, its declared type and each
/// variant's number.
pub(crate) struct Tags {
    pub(crate) container: TypeId,
    pub(crate) tag_type: TypeRef,
    pub(crate) numbers: Vec<u64>,
}

impl Checker<'_> {
    /// The tag of the either `def`, whose `count` variants are resolved.
    /// `None` after an error, which is reported once, whatever instances there
    /// are.
    pub(crate) fn either_tags(&mut self, def: DefId, count: usize) -> Option<Tags> {
        if self.layouts.failed_tags.contains(&def) {
            return None;
        }
        let tags = self.read_tags(def, count);
        if tags.is_none() {
            self.layouts.failed_tags.insert(def);
        }
        tags
    }

    fn read_tags(&mut self, def: DefId, count: usize) -> Option<Tags> {
        let declared = match self.res.def(def).tag_type().cloned() {
            Some(syntax) => {
                // As it is written: it has to be an integer whatever the
                // arguments are.
                let args = self.template_args(def);
                let env = self.env_of(def, args, None);
                let written = self.with_env(env, |c| c.resolve_type(&syntax));
                if written.is_error() {
                    // `resolve_type` reported it.
                    return None;
                }
                let container = (!written.is_ref)
                    .then(|| self.tag_container(written.id))
                    .flatten();
                let Some(container) = container else {
                    self.report_no_tag_type(written, syntax.span);
                    return None;
                };
                let ty = self.resolve_type(&syntax);
                if ty.is_error() {
                    return None;
                }
                self.layouts.tagged.push((def, ty, syntax.span));
                Some((ty, container))
            }
            None => None,
        };
        let width = declared.map(|(_, container)| self.bit_width(container));
        let slots = self.res.def(def).slots().to_vec();
        let mut numbers: Vec<u64> = Vec::with_capacity(count);
        let mut failed = false;
        // The previous variant's number, as written (a negative one below 0).
        let mut previous: Option<i128> = None;
        for &slot in &slots {
            let variant = self.res.def(slot);
            let span = variant.name_span;
            let tag = variant.tag().cloned();
            let value = match &tag {
                Some(expr) => self.tag_literal(expr, width.is_some()),
                None => Some(previous.map_or(0, |previous| previous + 1)),
            };
            let Some(value) = value else {
                failed = true;
                previous = None;
                numbers.push(0);
                continue;
            };
            previous = Some(value);
            let span = tag.as_ref().map_or(span, |expr| expr.span());
            if let Some(bits) = Self::fit_tag(value, width) {
                numbers.push(bits);
                continue;
            }
            // As it is written: one may be larger than any number here.
            let written = match &tag.as_deref() {
                Some(Expr::Number(text, _)) => text.clone(),
                Some(Expr::Call { args, .. }) => match args.as_slice() {
                    [Expr::Number(text, _)] => format!("-{text}"),
                    _ => value.to_string(),
                },
                _ => value.to_string(),
            };
            let holds = match declared {
                Some((ty, _)) => format!("`{}`", self.show(ty)),
                None => "64 bits".to_owned(),
            };
            self.diags.report_now(
                Diagnostic::error(
                    codes::E091,
                    format!("tag number {written} does not fit in {holds}"),
                )
                .label(span, true, "tag number out of range"),
            );
            failed = true;
            numbers.push(0);
        }
        if failed {
            return None;
        }
        self.check_unique_tags(&slots, &numbers)?;
        let container = declared.map_or_else(
            || Self::tag_type(numbers.iter().copied().max().unwrap_or(0)),
            |(_, container)| container,
        );
        let tag_type = declared.map_or(TypeRef::value(container), |(ty, _)| ty);
        Some(Tags {
            container,
            tag_type,
            numbers,
        })
    }

    /// The bit container a tag type is: a bit type itself (`@bit_native`
    /// its fixed width, which lowering bitcasts), or the one a
    /// structure of a single field holds (through nested ones). That none of
    /// them has an RAII hook is known later ([`Checker::check_tag_hooks`]).
    pub(crate) fn tag_container(&mut self, ty: TypeId) -> Option<TypeId> {
        if self.is_bit(ty) {
            return Some(match self.types.kind(ty) {
                TypeKind::BitNative => Self::bit_of_width(self.bit_width(ty)),
                _ => ty,
            });
        }
        match self.out.layouts.get(&ty)? {
            Layout::Object { fields } => match fields.as_slice() {
                [(_, field)] if !field.is_ref => {
                    let field = field.id;
                    self.tag_container(field)
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn report_no_tag_type(&mut self, ty: TypeRef, span: Span) {
        let shown = self.show(ty);
        self.diags.report_now(
            Diagnostic::error(codes::E091, format!("`{shown}` cannot be a tag type"))
                .label(span, true, "not one integer")
                .help("a tag type is a bit type, or a structure holding only one, with no hooks"),
        );
    }

    /// `E091` for each tag type that has an RAII hook, once every hook is
    /// known: a type may be laid out before its hooks were met.
    pub(crate) fn check_tag_hooks(&mut self) {
        for (def, ty, span) in std::mem::take(&mut self.layouts.tagged) {
            let hooked = self.has_hooks(ty.id, &mut HashMap::default());
            if hooked && self.layouts.failed_tags.insert(def) {
                self.report_no_tag_type(ty, span);
            }
        }
    }

    /// A variant's `= n`: an integer or character literal, or a negated
    /// integer one when the either `signed` (has a declared tag type).
    fn tag_literal(&mut self, expr: &Expr, signed: bool) -> Option<i128> {
        let (text, negative, span) = match expr {
            Expr::Number(text, span) => (text.as_str(), false, *span),
            Expr::Char(scalar, _) => return Some(i128::from(u32::from(*scalar))),
            Expr::Call { callee, args, .. }
                if matches!(&**callee, Expr::Ident(name, _) if name == NEGATE_HOOK)
                    && matches!(args.as_slice(), [Expr::Number(..)]) =>
            {
                let [Expr::Number(text, _)] = args.as_slice() else {
                    return None;
                };
                (text.as_str(), true, expr.span())
            }
            _ => {
                self.diags.report_now(
                    Diagnostic::error(codes::E091, "a tag number is an integer literal")
                        .label(expr.span(), true, "not an integer literal")
                        .help("write the number: `QUIT = 0x100`"),
                );
                return None;
            }
        };
        let magnitude = (!is_float_literal(text))
            .then(|| integer_magnitude(text))
            .flatten();
        let Some(magnitude) = magnitude else {
            self.diags.report_now(
                Diagnostic::error(codes::E091, "a tag number is an integer literal").label(
                    span,
                    true,
                    "not an integer",
                ),
            );
            return None;
        };
        // Past 64 bits, every width check fails.
        let magnitude = i128::try_from(magnitude.min(1 << 65)).unwrap_or(i128::MAX);
        if negative && !signed {
            self.diags.report_now(
                Diagnostic::error(codes::E091, "a negative tag number needs a tag type")
                    .label(span, true, "negative tag number")
                    .help("declare a signed tag type: `either(Int32) { … }`"),
            );
            return None;
        }
        Some(if negative { -magnitude } else { magnitude })
    }

    /// `value` at the tag's `width` (64 bits and unsigned with no declared
    /// type), two's complement when negative; `None` when it does not fit
    /// as either a signed or an unsigned number of that width.
    fn fit_tag(value: i128, width: Option<u32>) -> Option<u64> {
        let width = width.unwrap_or(64);
        let span = 1i128 << width;
        if value < -(span >> 1) || value >= span {
            return None;
        }
        let bits = value.rem_euclid(span);
        u64::try_from(bits).ok()
    }

    /// `E020` for two variants with one tag number.
    fn check_unique_tags(&mut self, slots: &[DefId], numbers: &[u64]) -> Option<()> {
        let mut seen: lilac_span::hash::HashMap<u64, DefId> = lilac_span::hash::HashMap::default();
        let mut ok = true;
        for (&slot, &number) in slots.iter().zip(numbers) {
            if let Some(&first) = seen.get(&number) {
                let first = self.res.def(first);
                let (first_name, first_span) = (first.name.clone(), first.name_span);
                let variant = self.res.def(slot);
                self.diags.report_now(
                    Diagnostic::error(
                        codes::E020,
                        format!(
                            "variants `{first_name}` and `{}` have the same tag number, {number}",
                            variant.name
                        ),
                    )
                    .label(variant.name_span, true, format!("tag number {number}"))
                    .label(first_span, false, "first given it here"),
                );
                ok = false;
            } else {
                seen.insert(number, slot);
            }
        }
        ok.then_some(())
    }

    /// The tag of the either `ty`: its declared type and numbers.
    pub(crate) fn tag_of(&self, ty: TypeId) -> Option<(TypeRef, Vec<u64>, bool)> {
        match self.out.layouts.get(&ty)? {
            Layout::Enum {
                tag_type,
                numbers,
                variants,
                ..
            } => Some((
                *tag_type,
                numbers.clone(),
                variants.iter().any(|(_, payload)| payload.is_some()),
            )),
            Layout::Object { .. } | Layout::Union { .. } => None,
        }
    }

    /// `@tag(value)`, `@is_tag(T, n)` and `@from_tag(T, n)`.
    pub(crate) fn check_tag_intrinsic(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        if intrinsic == Intrinsic::Tag {
            self.intrinsic_arity(name, 1, args.len(), span)?;
            let value = self.check_expr(fcx, &args[0], None);
            if value.ty.is_error() {
                // The argument reported it.
                return Err(self.diags.already_reported());
            }
            let value = self.auto_deref(value);
            let Some((tag_type, _, _)) = self.tag_of(value.ty.id) else {
                return Err(self.not_an_either(name, value.ty, args[0].span()));
            };
            return Ok(Called::Value(HirExpr::new(
                tag_type,
                span,
                HirExprKind::Tag(Box::new(value)),
            )));
        }
        let arity = self.intrinsic_arity(name, 2, args.len(), span);
        self.callee(fcx, args, arity)?;
        let either = self.size_of_operand(fcx, &args[0]);
        let either = self.callee(fcx, &args[1..], either)?;
        let tag = self
            .tag_of(either.id)
            .filter(|_| !either.is_ref)
            .ok_or_else(|| self.not_an_either(name, either, args[0].span()));
        let (tag_type, _, has_payloads) = self.callee(fcx, &args[1..], tag)?;
        if intrinsic == Intrinsic::FromTag && has_payloads {
            let shown = self.show(either);
            let error = self.diags.emit(
                Diagnostic::error(
                    codes::E091,
                    format!("`@from_tag` builds a variant with no payload; `{shown}` has payloads"),
                )
                .label(args[0].span(), true, "an either with payloads"),
            );
            return Err(self.callee_failed(fcx, &args[1..], error));
        }
        let number = self.check_expr(fcx, &args[1], Some(tag_type.id));
        let number = self.coerce(number, tag_type, args[1].span());
        if number.ty.is_error() {
            // `coerce` or the argument reported it.
            return Err(self.diags.already_reported());
        }
        let number = Box::new(number);
        Ok(Called::Value(if intrinsic == Intrinsic::FromTag {
            HirExpr::new(either, span, HirExprKind::FromTag(number))
        } else {
            HirExpr::new(
                Builtin::Bit8.value(),
                span,
                HirExprKind::IsTag {
                    number,
                    either: either.id,
                },
            )
        }))
    }

    fn not_an_either(&mut self, name: &str, ty: TypeRef, span: Span) -> ErrorGuaranteed {
        let shown = self.show(ty);
        let diagnostic = Diagnostic::error(
            codes::E010,
            format!("`{name}` needs an either, found `{shown}`"),
        )
        .label(span, true, "not an either");
        let diagnostic = if self.is_union(ty.id) {
            Diagnostic::error(
                codes::E088,
                format!("`{name}` needs a tag, and `{shown}` is a `tagless either`"),
            )
            .label(span, true, "no tag")
        } else {
            diagnostic
        };
        self.emit_requirement(
            diagnostic,
            Requirement::Mismatch {
                expected_ref: false,
            },
            &[ty.id],
        )
    }
}
