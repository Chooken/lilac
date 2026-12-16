//! Enums, typedefs, functions and variables, and the naming pass that
//! runs before anything is written.

use clang::{Entity, EntityKind, StorageClass, TypeKind};

use super::macros::{hex_spelling, tokens};
use super::types::{is_integer, peel};
use super::{usr, Doc, Extractor, Pending, Use};
use crate::ty::Ty;
use crate::Language;

/// How an enum's constants are written: their type, and whether it is
/// signed.
struct Integer {
    ty: String,
    signed: bool,
    /// The width in bits, for a flags enum.
    flags: Option<usize>,
}

impl Extractor<'_> {
    /// Names everything the declarations bind before any is written:
    /// records and enums, then typedefs, then the pointers typedefs name.
    pub(super) fn name_all(&mut self, entities: &[(String, Entity)]) {
        for (_, entity) in entities {
            if Self::is_tag(*entity) {
                self.name_tags(*entity);
            }
        }
        for (_, entity) in entities {
            if entity.get_kind() == EntityKind::TypedefDecl {
                self.name_typedef(*entity);
            }
        }
        for (_, entity) in entities {
            if entity.get_kind() == EntityKind::TypedefDecl {
                self.pointer_typedef(*entity);
            }
        }
    }

    /// Notes how a use of the typedef `entity` is written, and names the
    /// record or enum it names when that has no name of its own.
    fn name_typedef(&mut self, entity: Entity) {
        let Some(name) = entity.get_name() else {
            return;
        };
        if !self.config.binds(&name) || self.typedefs.contains_key(&name) {
            return;
        }
        let Some(under) = entity.get_typedef_underlying_type() else {
            return;
        };
        let lilac = self.lilac_name(&name);
        if self.is_flags(&name) && is_integer(under) {
            self.flag_widths
                .insert(lilac.clone(), under.get_sizeof().unwrap_or(0) * 8);
        }
        let peeled = peel(under);
        let usage = match peeled.get_kind() {
            TypeKind::Record | TypeKind::Enum => {
                if let Some(decl) = peeled.get_declaration() {
                    let key = usr(decl);
                    match self.tags.get(&key) {
                        Some(tag) if *tag == lilac => {
                            self.same_named.insert(name.clone());
                        }
                        Some(_) => {}
                        None => {
                            self.tags.insert(key, lilac.clone());
                            self.c_names.insert(lilac.clone(), name.clone());
                            self.same_named.insert(name.clone());
                        }
                    }
                }
                Use::Type(lilac)
            }
            TypeKind::Pointer if Self::function_of(peeled).is_some() => Use::FunctionPointer(lilac),
            _ if Self::function_of(peeled).is_some() => Use::Function(lilac),
            _ => Use::Type(lilac),
        };
        self.typedefs.insert(name, usage);
    }

    /// Marks a typedef naming a pointer, through other typedefs too: each
    /// use is the pointer written out.
    fn pointer_typedef(&mut self, entity: Entity) {
        let Some(name) = entity.get_name() else {
            return;
        };
        if !matches!(self.typedefs.get(&name), Some(Use::Type(_)))
            || self.same_named.contains(&name)
        {
            return;
        }
        let Some(under) = entity.get_typedef_underlying_type() else {
            return;
        };
        if let Ok(pointer @ (Ty::Ref(_) | Ty::RefUnknown | Ty::Func(_) | Ty::FuncAlias(_))) =
            self.map(under)
        {
            self.typedefs.insert(name, Use::Pointer(pointer));
        }
    }

    /// Whether the typedef or enum `name` is flags.
    fn is_flags(&self, name: &str) -> bool {
        name.ends_with("Flags") || self.config.flags.iter().any(|flags| flags == name)
    }

    /// A record's or enum's doc on the typedef naming it: given to its
    /// declaration when that has none.
    fn adopt_doc(&mut self, lilac: &str, raw: Option<String>) {
        let Some(raw) = raw else { return };
        let written = self
            .pending
            .values_mut()
            .flat_map(|pending| pending.iter_mut().rev())
            .find(|pending| pending.key == lilac);
        match written {
            Some(pending) => {
                if pending.doc.raw.is_none() {
                    pending.doc.raw = Some(raw);
                }
            }
            None => {
                self.later_docs.entry(lilac.to_owned()).or_insert(raw);
            }
        }
    }

    /// A typedef: an alias, of a function type for a function or a
    /// function pointer, of `BitsN` for flags.
    pub(super) fn typedef(&mut self, header: &str, entity: Entity) {
        let Some(name) = entity.get_name() else {
            return;
        };
        let Some(usage) = self.typedefs.get(&name).cloned() else {
            return;
        };
        if !self.done.insert(format!("typedef {name}")) {
            return;
        }
        if self.same_named.contains(&name) {
            if let Use::Type(lilac) = &usage {
                self.links.insert(name.clone(), lilac.clone());
                self.adopt_doc(lilac, entity.get_comment());
            }
            return;
        }
        let lilac = match &usage {
            Use::Pointer(pointer) => {
                self.pointer_written_out(header, &name, pointer, entity.get_comment());
                return;
            }
            Use::Type(lilac) | Use::FunctionPointer(lilac) | Use::Function(lilac) => lilac.clone(),
        };
        let Some(under) = entity.get_typedef_underlying_type() else {
            return;
        };
        let mut doc = Doc::new(entity.get_comment(), None);
        let text = if matches!(usage, Use::FunctionPointer(_) | Use::Function(_)) {
            let params = Self::param_names(entity);
            let function = Self::function_of(under)
                .ok_or_else(|| "a function libclang cannot read".to_owned());
            function
                .and_then(|function| self.pointer_signature(function, &params))
                .map(|sig| {
                    doc.params = params
                        .iter()
                        .cloned()
                        .zip(sig.params.iter().map(|(name, _)| name.clone()))
                        .collect();
                    format!("{lilac}: alias export function {}", sig.render())
                })
        } else if self.is_flags(&name) && is_integer(under) {
            let bits = under.get_sizeof().unwrap_or(0) * 8;
            self.flags_run = Some(super::macros::FlagsRun::new(lilac.clone(), bits));
            Ok(format!("{lilac}: alias Standard.Bits{bits}"))
        } else {
            self.map(under)
                .map(|ty| format!("{lilac}: alias {}", ty.slot()))
        };
        match text {
            Ok(text) => {
                doc.c_name = Self::c_name(&name, &lilac);
                self.push(header, &name, Pending::plain(lilac, doc, text));
            }
            Err(reason) => {
                self.typedefs.remove(&name);
                self.skip(header, &name, reason);
            }
        }
    }

    /// A pointer typedef: Lilac has no alias of a `ref`, so each use is
    /// the pointer written out, and `SKIPPED.md` says how. A doc link to
    /// it goes to the type it points at, which takes its doc when it has
    /// none.
    fn pointer_written_out(&mut self, header: &str, name: &str, pointer: &Ty, doc: Option<String>) {
        if let Ty::Ref(inner) = pointer {
            if let Ty::Named(target) = &**inner {
                self.links.insert(name.to_owned(), target.clone());
                self.adopt_doc(target, doc);
            }
        }
        let written = pointer.slot();
        self.skip(
            header,
            name,
            format!("a pointer typedef: write `{written}`"),
        );
    }

    /// The integer type an enum's constants take: `CInt` when every value
    /// fits it, else `CUint` when every one fits that, else the enum's
    /// own integer type. (C picks the type per target; a value fits both
    /// ways, so the bindings stay one.)
    fn enum_integer(&self, entity: Entity, values: &[(i64, u64)]) -> Result<Integer, String> {
        let under = entity
            .get_enum_underlying_type()
            .ok_or("an enum libclang cannot read")?;
        let canonical = under.get_canonical_type();
        let name = entity.get_name().unwrap_or_default();
        if !entity.is_anonymous() && self.is_flags(&name) && is_integer(under) {
            let bits = under.get_sizeof().unwrap_or(0) * 8;
            return Ok(Integer {
                ty: format!("Standard.Bits{bits}"),
                signed: false,
                flags: Some(bits),
            });
        }
        if matches!(canonical.get_kind(), TypeKind::Int | TypeKind::UInt) {
            let signed = canonical.is_signed_integer();
            let int_holds = |&(signed_value, unsigned_value): &(i64, u64)| {
                if signed {
                    i32::try_from(signed_value).is_ok()
                } else {
                    i32::try_from(unsigned_value).is_ok()
                }
            };
            if values.iter().all(int_holds) {
                return Ok(Integer {
                    ty: "CInt".to_owned(),
                    signed: true,
                    flags: None,
                });
            }
            let unsigned_holds = |&(signed_value, unsigned_value): &(i64, u64)| {
                if signed {
                    u32::try_from(signed_value).is_ok()
                } else {
                    u32::try_from(unsigned_value).is_ok()
                }
            };
            if values.iter().all(unsigned_holds) {
                return Ok(Integer {
                    ty: "CUint".to_owned(),
                    signed: false,
                    flags: None,
                });
            }
        }
        let ty = self.map(under)?;
        Ok(Integer {
            ty: ty.slot(),
            signed: under.is_signed_integer(),
            flags: None,
        })
    }

    /// An enum: an alias of its integer type (C allows any value of it)
    /// and a constant per enumerator. An unnamed enum's constants take
    /// the integer type.
    pub(super) fn enumeration(&mut self, header: &str, entity: Entity) {
        let key = usr(entity);
        if self.done.contains(&key) || !entity.is_definition() {
            return;
        }
        self.done.insert(key.clone());
        let constants: Vec<Entity> = entity
            .get_children()
            .into_iter()
            .filter(|child| child.get_kind() == EntityKind::EnumConstantDecl)
            .collect();
        let values: Vec<(i64, u64)> = constants
            .iter()
            .filter_map(Entity::get_enum_constant_value)
            .collect();
        let bound = self.tags.get(&key).cloned();
        let integer = match self.enum_integer(entity, &values) {
            Ok(integer) => integer,
            Err(reason) => {
                let name = bound
                    .clone()
                    .unwrap_or_else(|| "an unnamed enum".to_owned());
                self.skip(header, &name, reason);
                if bound.is_some() {
                    self.tags.remove(&key);
                }
                return;
            }
        };
        if let (Some(name), Some(bits)) = (&bound, integer.flags) {
            self.flag_widths.insert(name.clone(), bits);
        }
        let constant_type = match &bound {
            Some(name) => {
                let doc = Doc::new(entity.get_comment(), self.differing_c_name(name));
                let text = format!("{name}: alias {}", integer.ty);
                let link = self.link_name(name);
                self.push(header, &link, Pending::plain(name.clone(), doc, text));
                name.clone()
            }
            None => integer.ty.clone(),
        };
        for (constant, value) in constants.into_iter().zip(values) {
            let Some(c_name) = constant.get_name() else {
                continue;
            };
            let wanted = if bound.is_some() {
                !self.config.skips(&c_name)
            } else {
                self.config.binds(&c_name)
            };
            if !wanted {
                continue;
            }
            let lilac = self.lilac_name(&c_name);
            let text = format!(
                "{lilac}: {constant_type} => {}",
                enum_value(constant, value, &integer)
            );
            let doc = Doc::new(constant.get_comment(), Self::c_name(&c_name, &lilac));
            self.push(header, &c_name, Pending::plain(lilac, doc, text));
        }
    }

    /// A function: an `extern`, variadic when C's is. Inline functions
    /// have no symbol to link to.
    pub(super) fn function(&mut self, header: &str, entity: Entity) {
        let Some(name) = entity.get_name() else {
            return;
        };
        if !self.config.binds(&name) || !self.done.insert(format!("function {name}")) {
            return;
        }
        // One reason whether or not it is also `static` (SDL's
        // `SDL_FORCE_INLINE` is on some compilers only), so the targets'
        // entries merge.
        if entity.is_inline_function() {
            self.skip(header, &name, "an inline function");
            return;
        }
        if entity.get_storage_class() == Some(StorageClass::Static) {
            self.skip(header, &name, "a `static` function");
            return;
        }
        if self.config.language == Language::Cpp
            && entity
                .get_lexical_parent()
                .is_none_or(|parent| parent.get_kind() != EntityKind::LinkageSpec)
        {
            self.skip(header, &name, "a C++ function (not `extern \"C\"`)");
            return;
        }
        let Some(ty) = entity.get_type() else { return };
        let params = Self::param_names(entity);
        match self.signature(ty, &params) {
            Ok(mut sig) => {
                for param in Self::widen_signed(ty, &mut sig) {
                    self.skip(
                        header,
                        &format!("{name}({param})"),
                        "bound, but a negative value for this small signed parameter \
                         arrives wrong on some targets",
                    );
                }
                let lilac = self.lilac_name(&name);
                let symbol = if lilac == name {
                    String::new()
                } else {
                    format!(" \"{name}\"")
                };
                let text = format!("{lilac}: extern{symbol} function {}", sig.render());
                let mut doc = Doc::new(entity.get_comment(), Self::c_name(&name, &lilac));
                doc.params = params
                    .into_iter()
                    .zip(sig.params.iter().map(|(name, _)| name.clone()))
                    .collect();
                self.push(header, &name, Pending::plain(lilac, doc, text));
            }
            Err(reason) => self.skip(header, &name, reason),
        }
    }

    /// A variable: Lilac declares no `extern` variable, so it is listed.
    pub(super) fn variable(&mut self, header: &str, entity: Entity) {
        let Some(name) = entity.get_name() else {
            return;
        };
        if self.config.binds(&name) && self.done.insert(format!("variable {name}")) {
            self.skip(
                header,
                &name,
                "a variable (Lilac has no `extern` variables)",
            );
        }
    }
}

/// An enumerator's value as written: in hex for flags or when C writes
/// it in hex, else in decimal.
fn enum_value(
    constant: Entity,
    (signed_value, unsigned_value): (i64, u64),
    integer: &Integer,
) -> String {
    let body: Vec<(bool, String)> = tokens(constant).into_iter().skip(2).collect();
    if let Some(bits) = integer.flags {
        let masked = mask(unsigned_value, bits);
        return hex_spelling(&body, masked).unwrap_or_else(|| format!("0x{masked:X}"));
    }
    let bits = if integer.signed { 64 } else { 32 };
    if let Some(hex) = hex_spelling(&body, mask(unsigned_value, bits)) {
        if !integer.signed || signed_value >= 0 {
            return hex;
        }
    }
    if integer.signed {
        signed_value.to_string()
    } else {
        unsigned_value.to_string()
    }
}

/// `value`'s low `bits` bits.
pub(super) fn mask(value: u64, bits: usize) -> u64 {
    if bits >= 64 {
        value
    } else {
        value & ((1u64 << bits) - 1)
    }
}
