//! A C type as the bindings write it, and how it is spelled in a slot (a
//! parameter, a field, an out) and when held by a generic or an array.

/// A mapped C type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    /// A type by name: `CInt`, `Standard.Uint32`, `SDL_Rect`, `CString`.
    Named(String),
    /// A pointer to a type.
    Ref(Box<Ty>),
    /// `void *`, or a pointer to a type with no binding.
    RefUnknown,
    /// A pointer to a function, written out.
    Func(Box<Sig>),
    /// A pointer to a function, by its alias.
    FuncAlias(String),
    /// A C array of a length.
    Array(Box<Ty>, usize),
}

impl Ty {
    /// The type in a slot: `ref T`, `ref unknown`, `@array(T, n)`.
    pub fn slot(&self) -> String {
        match self {
            Self::Named(name) => name.clone(),
            Self::Ref(inner) => match **inner {
                Self::Ref(_) | Self::RefUnknown | Self::Func(_) | Self::FuncAlias(_) => {
                    format!("ref {}", inner.held())
                }
                _ => format!("ref {}", inner.slot()),
            },
            Self::RefUnknown => "ref unknown".to_owned(),
            Self::Func(sig) => format!("ref export function {}", sig.render()),
            Self::FuncAlias(name) => format!("ref {name}"),
            Self::Array(element, length) => format!("@array({}, {length})", element.held()),
        }
    }

    /// The type in a field or a union member: [`Ty::slot`], but a pointer
    /// to a type is `unsafe ref T`, since the compiler checks no
    /// reference a structure keeps (`docs/memory-safety-plan.md`, rule 1).
    /// `ref unknown` and function pointers are never checked anyway.
    pub fn stored(&self) -> String {
        match self {
            Self::Ref(_) => format!("unsafe {}", self.slot()),
            _ => self.slot(),
        }
    }

    /// The type as a value a generic or an array holds: pointers are
    /// `CPointer[T]` and `CVoidPointer`, which hold their address.
    pub fn held(&self) -> String {
        match self {
            Self::Ref(inner) => format!("CPointer[{}]", inner.held()),
            Self::RefUnknown | Self::Func(_) | Self::FuncAlias(_) => "CVoidPointer".to_owned(),
            Self::Named(_) | Self::Array(..) => self.slot(),
        }
    }
}

/// A C function type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sig {
    /// Each parameter's Lilac name and type.
    pub params: Vec<(String, Ty)>,
    /// The result, `None` for `void`.
    pub result: Option<Ty>,
    /// Whether it takes `...`.
    pub variadic: bool,
}

impl Sig {
    /// The parameters and outs: `(a: CInt, b: ref unknown) result: CBool`.
    pub fn render(&self) -> String {
        let mut params: Vec<String> = self
            .params
            .iter()
            .map(|(name, ty)| format!("{name}: {}", ty.slot()))
            .collect();
        if self.variadic {
            params.push("...".to_owned());
        }
        let outs = match &self.result {
            None => "nothing".to_owned(),
            Some(ty) => format!("{}: {}", self.result_name(), ty.slot()),
        };
        format!("({}) {outs}", params.join(", "))
    }

    /// The out's name: `result`, unless a parameter has it.
    pub fn result_name(&self) -> &'static str {
        if self.params.iter().any(|(name, _)| name == "result") {
            "result_value"
        } else {
            "result"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Sig, Ty};

    fn named(name: &str) -> Ty {
        Ty::Named(name.to_owned())
    }

    #[test]
    fn pointers_to_pointers_hold_their_address() {
        let deep = Ty::Ref(Box::new(Ty::Ref(Box::new(Ty::Ref(Box::new(named(
            "CInt",
        )))))));
        assert_eq!(deep.slot(), "ref CPointer[CPointer[CInt]]");
        assert_eq!(Ty::Ref(Box::new(Ty::RefUnknown)).slot(), "ref CVoidPointer");
        assert_eq!(
            Ty::Ref(Box::new(Ty::RefUnknown)).stored(),
            "unsafe ref CVoidPointer"
        );
        assert_eq!(Ty::RefUnknown.stored(), "ref unknown");
        assert_eq!(
            Ty::Ref(Box::new(named("SDL_Window"))).slot(),
            "ref SDL_Window"
        );
        let windows = Ty::Array(Box::new(Ty::Ref(Box::new(named("SDL_Window")))), 2);
        assert_eq!(windows.slot(), "@array(CPointer[SDL_Window], 2)");
    }

    #[test]
    fn functions_render_their_slots() {
        let sig = Sig {
            params: vec![("result".to_owned(), Ty::RefUnknown)],
            result: Some(named("CBool")),
            variadic: true,
        };
        assert_eq!(
            sig.render(),
            "(result: ref unknown, ...) result_value: CBool"
        );
        let pointer = Ty::Func(Box::new(Sig {
            params: Vec::new(),
            result: None,
            variadic: false,
        }));
        assert_eq!(pointer.slot(), "ref export function () nothing");
        assert_eq!(pointer.stored(), "ref export function () nothing");
        assert_eq!(pointer.held(), "CVoidPointer");
    }
}
