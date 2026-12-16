//! C types to the types the bindings write (`ty.rs`).

use clang::{Entity, EntityKind, Type, TypeKind};

use super::{local_name, Extractor, Use};
use crate::ty::{Sig, Ty};

/// The Lilac type of a typedef every C library shares, by its name.
fn known_typedef(name: &str) -> Option<Result<&'static str, &'static str>> {
    let ty = match name {
        "size_t" | "uintptr_t" => "Standard.Uint",
        "ptrdiff_t" | "intptr_t" | "ssize_t" => "Standard.Int",
        "int8_t" => "Standard.Int8",
        "int16_t" => "Standard.Int16",
        "int32_t" => "Standard.Int32",
        "int64_t" => "Standard.Int64",
        "uint8_t" => "Standard.Uint8",
        "uint16_t" => "Standard.Uint16",
        "uint32_t" => "Standard.Uint32",
        "uint64_t" => "Standard.Uint64",
        "wchar_t" => "CWchar",
        "va_list" | "__builtin_va_list" | "__gnuc_va_list" => return Some(Err("a `va_list`")),
        _ => return None,
    };
    Some(Ok(ty))
}

/// The Lilac type of a builtin C type.
fn builtin(kind: TypeKind) -> Option<Result<&'static str, &'static str>> {
    let ty = match kind {
        TypeKind::Bool => "CBool",
        TypeKind::CharS | TypeKind::CharU => "CChar",
        TypeKind::SChar => "CSchar",
        TypeKind::UChar => "CUchar",
        TypeKind::Short => "CShort",
        TypeKind::UShort => "CUshort",
        TypeKind::Int => "CInt",
        TypeKind::UInt => "CUint",
        TypeKind::Long => "CLong",
        TypeKind::ULong => "CUlong",
        TypeKind::LongLong => "CLongLong",
        TypeKind::ULongLong => "CUlongLong",
        TypeKind::Float => "CFloat",
        TypeKind::Double => "CDouble",
        TypeKind::WChar => "CWchar",
        TypeKind::Char16 => "Standard.Uint16",
        TypeKind::Char32 => "Standard.Uint32",
        TypeKind::Half | TypeKind::Float16 => "Standard.Float16",
        TypeKind::LongDouble => return Some(Err("`long double`")),
        TypeKind::Int128 | TypeKind::UInt128 => return Some(Err("a 128-bit integer")),
        TypeKind::Float128 => return Some(Err("a 128-bit float")),
        _ => return None,
    };
    Some(Ok(ty))
}

/// `ty` without the sugar that names nothing: `struct X` as written, an
/// attribute, and what libclang does not expose (taken canonical).
pub(super) fn peel(ty: Type) -> Type {
    let mut ty = ty;
    loop {
        ty = match ty.get_kind() {
            TypeKind::Elaborated => match ty.get_elaborated_type() {
                Some(inner) => inner,
                None => return ty,
            },
            TypeKind::Attributed => match ty.get_modified_type() {
                Some(inner) => inner,
                None => return ty,
            },
            TypeKind::Unexposed => {
                let canonical = ty.get_canonical_type();
                if canonical.get_kind() == TypeKind::Unexposed {
                    return ty;
                }
                canonical
            }
            _ => return ty,
        };
    }
}

/// The type a typedef names.
fn underlying(ty: Type) -> Option<Type> {
    ty.get_declaration()?.get_typedef_underlying_type()
}

/// The typedef's name of a typedef type.
fn typedef_name(ty: Type) -> Option<String> {
    ty.get_typedef_name()
        .or_else(|| ty.get_declaration()?.get_name())
}

/// Whether `ty` is an integer type, through typedefs and enums.
pub(super) fn is_integer(ty: Type) -> bool {
    let canonical = ty.get_canonical_type();
    let kind = match canonical.get_kind() {
        TypeKind::Enum => match canonical
            .get_declaration()
            .and_then(|decl| decl.get_enum_underlying_type())
        {
            Some(inner) => inner.get_canonical_type().get_kind(),
            None => return false,
        },
        kind => kind,
    };
    matches!(
        kind,
        TypeKind::CharS
            | TypeKind::CharU
            | TypeKind::SChar
            | TypeKind::UChar
            | TypeKind::Short
            | TypeKind::UShort
            | TypeKind::Int
            | TypeKind::UInt
            | TypeKind::Long
            | TypeKind::ULong
            | TypeKind::LongLong
            | TypeKind::ULongLong
            | TypeKind::WChar
            | TypeKind::Char16
            | TypeKind::Char32
    )
}

/// Whether `ty` is a signed 8- or 16-bit integer, through typedefs and
/// enums. Plain `char` is not: it is text, and its sign is the target's.
fn is_signed_small(ty: Type) -> bool {
    let canonical = ty.get_canonical_type();
    let kind = match canonical.get_kind() {
        TypeKind::Enum => canonical
            .get_declaration()
            .and_then(|decl| decl.get_enum_underlying_type())
            .map(|inner| inner.get_canonical_type().get_kind()),
        kind => Some(kind),
    };
    matches!(kind, Some(TypeKind::SChar | TypeKind::Short))
}

/// The integer registers an argument of type `ty` may take.
fn registers(ty: Type) -> usize {
    match ty.get_canonical_type().get_kind() {
        TypeKind::Float | TypeKind::Double | TypeKind::Half | TypeKind::Float16 => 0,
        TypeKind::Record => 2,
        _ => 1,
    }
}

/// How many integer arguments surely travel in registers: the eight of
/// Arm64, whose Apple ABI packs the rest on the stack by size.
const REGISTER_ARGUMENTS: usize = 8;

/// The calling conventions the bindings call by: the target's C one.
fn plain_convention(ty: Type) -> Result<(), String> {
    use clang::CallingConvention as C;
    match ty.get_calling_convention() {
        None | Some(C::Cdecl | C::Aapcs | C::AapcsVfp | C::SysV64 | C::Win64 | C::Unexposed) => {
            Ok(())
        }
        Some(other) => Err(format!(
            "a function with the `{other:?}` calling convention"
        )),
    }
}

impl Extractor<'_> {
    /// The type of a slot (a field, a parameter, an out) of type `ty`, or
    /// why it has none, as a phrase.
    pub(super) fn map(&self, ty: Type) -> Result<Ty, String> {
        let ty = peel(ty);
        let kind = ty.get_kind();
        if let Some(result) = builtin(kind) {
            return result
                .map(|name| Ty::Named(name.to_owned()))
                .map_err(str::to_owned);
        }
        match kind {
            TypeKind::Typedef => self.typedef_use(ty),
            TypeKind::Record | TypeKind::Enum => self.tag_use(ty),
            TypeKind::Pointer => self.pointer(
                ty.get_pointee_type()
                    .ok_or("a pointer libclang cannot read")?,
            ),
            TypeKind::ConstantArray => {
                let element = ty
                    .get_element_type()
                    .ok_or("an array libclang cannot read")?;
                let length = ty.get_size().ok_or("an array libclang cannot read")?;
                Ok(Ty::Array(Box::new(self.map(element)?), length))
            }
            TypeKind::IncompleteArray => Err("an array of no length".to_owned()),
            TypeKind::Void => Err("`void`".to_owned()),
            TypeKind::FunctionPrototype | TypeKind::FunctionNoPrototype => {
                Err("a function type".to_owned())
            }
            TypeKind::Vector | TypeKind::ExtVector => Err("a vector type".to_owned()),
            TypeKind::Complex => Err("a complex number".to_owned()),
            _ => Err(format!("the type `{}`", ty.get_display_name())),
        }
    }

    /// A use of the typedef `ty`: by its binding, else the type it names.
    fn typedef_use(&self, ty: Type) -> Result<Ty, String> {
        let name = typedef_name(ty).unwrap_or_default();
        if let Some(known) = known_typedef(&name) {
            return known
                .map(|lilac| Ty::Named(lilac.to_owned()))
                .map_err(str::to_owned);
        }
        match self.typedefs.get(&name) {
            Some(Use::Type(lilac)) => Ok(Ty::Named(lilac.clone())),
            Some(Use::Pointer(pointer)) => Ok(pointer.clone()),
            Some(Use::FunctionPointer(lilac)) => Ok(Ty::FuncAlias(lilac.clone())),
            Some(Use::Function(_)) => Err("a function type".to_owned()),
            None => match underlying(ty) {
                Some(inner) => self.map(inner),
                None => self.map(ty.get_canonical_type()),
            },
        }
    }

    /// A use of a structure, union or enum.
    fn tag_use(&self, ty: Type) -> Result<Ty, String> {
        let decl = ty.get_declaration().ok_or("a type libclang cannot read")?;
        if let Some(name) = self.tags.get(&super::usr(decl)) {
            return Ok(Ty::Named(name.clone()));
        }
        if ty.get_kind() == TypeKind::Enum {
            let inner = decl
                .get_enum_underlying_type()
                .ok_or("an enum libclang cannot read")?;
            return self.map(inner);
        }
        Err(format!("`{}`, which has no binding", ty.get_display_name()))
    }

    /// A pointer to `pointee`: `ref unknown` for `void` or what has no
    /// binding, `CString` for `char`, a function value for a function.
    pub(super) fn pointer(&self, pointee: Type) -> Result<Ty, String> {
        let peeled = peel(pointee);
        match peeled.get_kind() {
            TypeKind::Void => Ok(Ty::RefUnknown),
            TypeKind::CharS | TypeKind::CharU => Ok(Ty::Named("CString".to_owned())),
            TypeKind::FunctionPrototype | TypeKind::FunctionNoPrototype => {
                let sig = self.pointer_signature(peeled, &[])?;
                Ok(Ty::Func(Box::new(sig)))
            }
            TypeKind::Typedef => {
                let name = typedef_name(peeled).unwrap_or_default();
                if let Some(Use::Function(lilac)) = self.typedefs.get(&name) {
                    return Ok(Ty::FuncAlias(lilac.clone()));
                }
                if known_typedef(&name).is_none() && !self.typedefs.contains_key(&name) {
                    if let Some(inner) = underlying(peeled) {
                        return self.pointer(inner);
                    }
                }
                Ok(self
                    .map(peeled)
                    .map_or(Ty::RefUnknown, |inner| Ty::Ref(Box::new(inner))))
            }
            _ => Ok(self
                .map(peeled)
                .map_or(Ty::RefUnknown, |inner| Ty::Ref(Box::new(inner)))),
        }
    }

    /// The signature of the function type `function`, its parameters named
    /// by `params` (C names; an unnamed one is `argN`).
    pub(super) fn signature(&self, function: Type, params: &[String]) -> Result<Sig, String> {
        plain_convention(function)?;
        let mut sig = Sig {
            params: Vec::new(),
            result: None,
            variadic: function.is_variadic(),
        };
        let types = if function.get_kind() == TypeKind::FunctionNoPrototype {
            Vec::new()
        } else {
            function
                .get_argument_types()
                .ok_or("a function libclang cannot read")?
        };
        for (index, ty) in types.into_iter().enumerate() {
            let name = params
                .get(index)
                .filter(|name| !name.is_empty())
                .map_or_else(|| format!("arg{}", index + 1), |name| local_name(name));
            let mapped = self
                .map(ty)
                .map_err(|reason| format!("its parameter `{name}` is {reason}"))?;
            sig.params.push((name, mapped));
        }
        let result = function
            .get_result_type()
            .ok_or("a function libclang cannot read")?;
        if peel(result).get_canonical_type().get_kind() != TypeKind::Void {
            sig.result = Some(
                self.map(result)
                    .map_err(|reason| format!("its result is {reason}"))?,
            );
        }
        Ok(sig)
    }

    /// Widens the signed 8- and 16-bit parameters of the function type
    /// `function` in its signature `sig` to `CInt`. C reads such an argument
    /// as a 32-bit register filled with its sign, and the compiler fills a
    /// small value with zeros, knowing no sign; converting to `CInt` at the
    /// call fills it right. A parameter that may travel on the stack keeps
    /// its type, since there a wider one would move those after it; returns
    /// their names.
    pub(super) fn widen_signed(function: Type, sig: &mut Sig) -> Vec<String> {
        let mut kept = Vec::new();
        let mut used = 0;
        let types = function.get_argument_types().unwrap_or_default();
        for (ty, (name, mapped)) in types.into_iter().zip(&mut sig.params) {
            if is_signed_small(ty) {
                if used < REGISTER_ARGUMENTS {
                    *mapped = Ty::Named("CInt".to_owned());
                } else {
                    kept.push(name.clone());
                }
            }
            used += registers(ty);
        }
        kept
    }

    /// Widens the signed 8- or 16-bit result of a function type that Lilac
    /// functions are given as (a callback), which hands the result to C, as
    /// [`Self::widen_signed`] does an argument.
    fn widen_signed_result(function: Type, sig: &mut Sig) {
        if function.get_result_type().is_some_and(is_signed_small) {
            sig.result = Some(Ty::Named("CInt".to_owned()));
        }
    }

    /// The signature of a function pointer's type. Its parameters keep
    /// their sizes: C fills them, or does not, for a callback to read.
    pub(super) fn pointer_signature(
        &self,
        function: Type,
        params: &[String],
    ) -> Result<Sig, String> {
        let mut sig = self.signature(function, params)?;
        Self::widen_signed_result(function, &mut sig);
        Ok(sig)
    }

    /// The C names of the parameters a declaration names (a function, or a
    /// typedef or field of a function type).
    pub(super) fn param_names(entity: Entity) -> Vec<String> {
        super::params_of(entity)
            .into_iter()
            .map(|param| param.get_name().unwrap_or_default())
            .collect()
    }

    /// The function type a typedef of a function or a function pointer
    /// names, through other typedefs.
    pub(super) fn function_of(ty: Type) -> Option<Type> {
        let mut ty = peel(ty);
        if ty.get_kind() == TypeKind::Pointer {
            ty = peel(ty.get_pointee_type()?);
        }
        loop {
            match ty.get_kind() {
                TypeKind::FunctionPrototype | TypeKind::FunctionNoPrototype => return Some(ty),
                TypeKind::Typedef => ty = peel(underlying(ty)?),
                _ => return None,
            }
        }
    }

    /// Whether `entity` is a record or enum declaration.
    pub(super) fn is_tag(entity: Entity) -> bool {
        matches!(
            entity.get_kind(),
            EntityKind::StructDecl | EntityKind::UnionDecl | EntityKind::EnumDecl
        )
    }
}
