//! Finding the function that is tried, and writing the one that calls it.

use std::fmt::Write as _;

use lilac_ast::{FuncDecl, Item, ItemKind, Param};

/// A function of a file, and the type it belongs to.
pub struct Found<'a> {
    name: &'a str,
    func: &'a FuncDecl,
    owner: Option<&'a Item>,
}

/// The function whose name is at `offset`.
pub fn function_at<'a>(
    items: &'a [Item],
    owner: Option<&'a Item>,
    offset: usize,
) -> Option<Found<'a>> {
    items.iter().find_map(|item| {
        let start = item.span.lo.0 as usize;
        let inside = start <= offset && offset <= item.span.hi.0 as usize;
        match &item.kind {
            ItemKind::Func(func) => {
                (inside && offset <= start + item.name.len()).then_some(Found {
                    name: &item.name,
                    func,
                    owner,
                })
            }
            ItemKind::Object { members, .. } | ItemKind::Enum { members, .. } if inside => {
                function_at(members, Some(item), offset)
            }
            ItemKind::Private { items } if inside => function_at(items, owner, offset),
            _ => None,
        }
    })
}

/// The function that is added to the file: its text, and where in it things are.
pub struct Call {
    pub name: String,
    pub text: String,
    /// The stretch of each input's statement, counted from the text's start.
    pub inputs: Vec<(usize, usize)>,
    /// What the function gives.
    pub gives: Vec<Given>,
    /// Where it returns after the function failed.
    pub failed: Option<usize>,
}

/// One of the values that the function gives.
pub struct Given {
    pub name: String,
    pub type_name: String,
    /// Where the variable for it is, in [`Call::text`].
    pub offset: usize,
    pub is_failure: bool,
}

impl Found<'_> {
    fn is_method(&self) -> bool {
        self.func.params.first().is_some_and(Param::is_receiver)
    }

    /// The name and the type of input `index`, as `source` has them.
    fn input(&self, source: &str, index: usize) -> (String, String) {
        match self.owner {
            Some(owner) if index == 0 && self.is_method() => {
                ("self".to_owned(), owner.name.clone())
            }
            _ => {
                let param = &self.func.params[index];
                (param.name.clone(), type_text(source, param))
            }
        }
    }

    /// Why it can't be called with `count` inputs, if it can't.
    fn check(&self, source: &str, count: usize) -> Result<(), String> {
        let is_generic = |owner: &Item| {
            matches!(&owner.kind,
                ItemKind::Object { generic_params, .. } | ItemKind::Enum { generic_params, .. }
                    if !generic_params.is_empty())
        };
        if self.func.written_generics() > 0 || self.owner.is_some_and(is_generic) {
            return Err("a generic function can't be tried by itself".to_owned());
        }
        if self.name.starts_with('@') || self.func.is_extern {
            return Err(format!("`{}` can't be tried", self.name));
        }
        let wanted = self.func.params.len();
        if count == wanted {
            return Ok(());
        }

        let slots: Vec<String> = (0..wanted)
            .map(|index| {
                let (name, ty) = self.input(source, index);
                format!("{name}: {ty}")
            })
            .collect();
        Err(match wanted {
            0 => format!("`{}` takes no inputs", self.name),
            1 => format!("`{}` takes 1 input: {}", self.name, slots[0]),
            _ => format!(
                "`{}` takes {wanted} inputs: {}",
                self.name,
                slots.join(", ")
            ),
        })
    }
}

/// The type of `param` as `source` has it, without what says that it is a reference.
fn type_text(source: &str, param: &Param) -> String {
    let text = &source[param.ty.span.lo.0 as usize..param.ty.span.hi.0 as usize];
    let words = ["readonly ", "lent ", "ref "];
    let bare = words.iter().find_map(|word| text.strip_prefix(word));
    bare.unwrap_or(text).trim().to_owned()
}

impl Call {
    /// Writes the function that calls `found` with `inputs`. The error says why it can't be.
    pub fn write(source: &str, found: &Found, inputs: &[String]) -> Result<Self, String> {
        found.check(source, inputs.len())?;

        let mut name = "tried_call".to_owned();
        while source.contains(&name) {
            name.push('_');
        }
        let mut call = Self {
            text: format!("\n\n{name}: function () nothing {{\n"),
            name,
            inputs: Vec::new(),
            gives: Vec::new(),
            failed: None,
        };
        let args = call.write_inputs(source, found, inputs);
        let callee = if found.is_method() {
            let object = args[0].trim_start_matches("ref ");
            format!("{object}.{}({})", found.name, args[1..].join(", "))
        } else {
            let owner = found
                .owner
                .map_or(String::new(), |owner| format!("{}.", owner.name));
            format!("{owner}{}({})", found.name, args.join(", "))
        };
        call.write_call(source, found.func, &callee);
        Ok(call)
    }

    /// A variable for each input, and how each is passed.
    fn write_inputs(&mut self, source: &str, found: &Found, inputs: &[String]) -> Vec<String> {
        let mut args = Vec::new();
        for (index, (param, input)) in found.func.params.iter().zip(inputs).enumerate() {
            let start = self.text.len();
            if param.ty.takes_any_function() {
                // One without a type of its own.
                args.push(input.clone());
            } else {
                let place = format!("{}_in_{index}", self.name);
                let (_, ty) = found.input(source, index);
                // On a line of its own, so that a comment ends there.
                let _ = writeln!(self.text, "    {place}: {ty} = {input}");
                let is_lent = param.ty.is_ref && !param.ty.is_readonly;
                args.push(if is_lent {
                    format!("ref {place}")
                } else {
                    place
                });
            }
            self.inputs.push((start, self.text.len()));
        }
        args
    }

    fn write_call(&mut self, source: &str, func: &FuncDecl, callee: &str) {
        self.text.push_str("    ");
        self.write_outs(source, &func.returns, "out", false);
        if !func.returns.is_empty() {
            // A call that may fail says by itself that it gives a reference.
            let is_ref = func.failures.is_none() && func.returns.iter().any(|out| out.ty.is_ref);
            self.text.push_str(if is_ref { " = ref " } else { " = " });
        }
        self.text.push_str(callee);

        if let Some(failures) = &func.failures {
            self.text.push_str(" else ");
            let caught: Vec<String> = (failures.iter().enumerate())
                .map(|(index, out)| {
                    format!("{}_why_{index}: {}", self.name, type_text(source, out))
                })
                .collect();
            if !caught.is_empty() {
                let _ = write!(self.text, "-> {} ", caught.join(", "));
            }
            self.text.push_str("{\n");
            // What is caught isn't noted, so each is given a name once more.
            for (index, out) in failures.iter().enumerate() {
                self.text.push_str("        ");
                let one = std::slice::from_ref(out);
                self.write_outs(source, one, &format!("failure_{index}"), true);
                let _ = writeln!(self.text, " = {}_why_{index}", self.name);
            }
            self.failed = Some(self.text.len() + 8);
            self.text.push_str("        return\n    }");
        }
        self.text.push_str("\n}\n");
    }

    /// A variable for each of `outs`, with commas between them.
    fn write_outs(&mut self, source: &str, outs: &[Param], kind: &str, is_failure: bool) {
        for (index, out) in outs.iter().enumerate() {
            if index > 0 {
                self.text.push_str(", ");
            }
            let word = match (out.ty.is_readonly, out.ty.is_ref) {
                (true, _) => "readonly ",
                (_, true) => "ref ",
                _ => "",
            };
            let type_name = type_text(source, out);
            let offset = self.text.len();
            let _ = write!(self.text, "{}_{kind}_{index}: {word}{type_name}", self.name);
            self.gives.push(Given {
                name: out.name.clone(),
                type_name,
                offset,
                is_failure,
            });
        }
    }
}
