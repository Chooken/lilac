//! What a Windows debugger needs to show Lilac's values: type names spelled
//! as C++ (the only ones a `.natvis` file and the debuggers' expressions can
//! name), and a `.natvis` for what the compiler itself lays out, each either
//! by its variant's name and a `@byte_buffer` as its text. A library's
//! `lilac.toml` names one for its own types (`link.natvis`).

use std::fmt::Write as _;

use crate::debug::DebugSources;
use crate::LirModule;

/// The type `name`, as Lilac writes it, spelled as C++:
/// `Standard.Optional[@bit32]` is `Standard::Optional<unsigned int>`, and a
/// builtin type is in the namespace `lilac`.
#[must_use]
pub fn spelling(name: &str) -> String {
    let mut out = String::new();
    let mut rest = name.trim_start_matches('.');
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        if c == '@' {
            let end = after.find(|c: char| !c.is_alphanumeric() && c != '_');
            let word = &after[..end.unwrap_or(after.len())];
            match scalar(word) {
                Some(scalar) => out.push_str(scalar),
                None => {
                    let _ = write!(out, "lilac::{word}");
                }
            }
            rest = &after[word.len()..];
            continue;
        }
        match c {
            '.' => out.push_str("::"),
            '[' | '(' => out.push('<'),
            ']' | ')' => out.push('>'),
            // C++ writes its arguments with no space.
            ' ' if out.ends_with(',') => {}
            c => out.push(c),
        }
        rest = after;
    }
    // The builtin layouts have no `@` here.
    if name == "byte_buffer" || name == "format_args" {
        return format!("lilac::{out}");
    }
    out
}

/// The C++ name of the scalar `@word`.
fn scalar(word: &str) -> Option<&'static str> {
    Some(match word {
        "bit8" => "unsigned char",
        "bit16" => "unsigned short",
        "bit32" => "unsigned int",
        "bit64" | "bit_native" => "unsigned __int64",
        "fbit32" => "float",
        "fbit64" => "double",
        _ => return None,
    })
}

/// The `.natvis` of `module`'s eithers and of `@byte_buffer`.
#[must_use]
pub fn text(module: &LirModule, sources: &DebugSources) -> String {
    let mut out = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
        "<!-- Written by `lilac build`: how a debugger shows the program's eithers. -->\n",
        "<AutoVisualizer xmlns=\"http://schemas.microsoft.com/vstudio/debugger/natvis/2010\">\n",
        "  <Type Name=\"lilac::byte_buffer\">\n",
        "    <DisplayString>{data,[len]s8}</DisplayString>\n",
        "    <StringView>data,[len]s8</StringView>\n",
        "  </Type>\n",
    ));
    let mut layouts: Vec<&String> = module.layouts.keys().collect();
    layouts.sort();
    for layout in layouts {
        let Some(variants) = sources.variants(layout) else {
            continue;
        };
        let name = escaped(&spelling(sources.type_name(layout)));
        let _ = writeln!(out, "  <Type Name=\"{name}\">");
        for variant in variants {
            let (shown, number) = (&variant.name, variant.number);
            let value = if variant.has_payload {
                format!("{shown}({{payload.{shown}}})")
            } else {
                shown.clone()
            };
            let _ = writeln!(
                out,
                "    <DisplayString Condition=\"tag == {number}\">{value}</DisplayString>"
            );
        }
        out.push_str("    <DisplayString>no variant has the tag {tag}</DisplayString>\n");
        out.push_str("    <Expand>\n");
        for variant in variants.iter().filter(|variant| variant.has_payload) {
            let (shown, number) = (&variant.name, variant.number);
            let _ = writeln!(
                out,
                "      <Item Name=\"{shown}\" Condition=\"tag == {number}\">payload.{shown}</Item>"
            );
        }
        out.push_str("    </Expand>\n  </Type>\n");
    }
    out.push_str("</AutoVisualizer>\n");
    out
}

/// `text` inside an XML attribute.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use lilac_span::hash::HashMap;

    use lilac_target::Target;

    use super::{spelling, text};
    use crate::debug::{DebugSources, DebugVariant};
    use crate::{LirLayout, LirLayoutKind, LirModule};

    #[test]
    fn eithers_show_their_variant() {
        let mut module = LirModule::new(Target::parse("x86_64-pc-windows-msvc").expect("a target"));
        let layout = LirLayout {
            kind: LirLayoutKind::Tagged,
            size: 1,
            align: 1,
            fields: Vec::new(),
        };
        module.layouts.insert("Box[Color]".to_owned(), layout);
        let variant = |name: &str, number, has_payload| DebugVariant {
            name: name.to_owned(),
            number,
            has_payload,
        };
        let variants = vec![variant("Red", 0, false), variant("Custom", 7, true)];
        let variants = HashMap::from_iter([
            ("Box[Color]".to_owned(), variants),
            // Not in the module, so not in the file.
            ("Gone".to_owned(), Vec::new()),
        ]);
        let text = text(&module, &DebugSources::default().with_variants(variants));
        for line in [
            "<Type Name=\"Box&lt;Color&gt;\">",
            "<DisplayString Condition=\"tag == 0\">Red</DisplayString>",
            "<DisplayString Condition=\"tag == 7\">Custom({payload.Custom})</DisplayString>",
            "<Item Name=\"Custom\" Condition=\"tag == 7\">payload.Custom</Item>",
        ] {
            assert!(text.contains(line), "no {line} in:\n{text}");
        }
        assert!(!text.contains("Gone"), "{text}");
    }

    #[test]
    fn types_are_spelled_as_cpp() {
        for (lilac, cpp) in [
            ("Point", "Point"),
            ("Standard.Int", "Standard::Int"),
            (
                "Standard.Collections.Map[Standard.String, A.B[@bit32]]",
                "Standard::Collections::Map<Standard::String,A::B<unsigned int>>",
            ),
            ("Pair[@bit_native, @fbit32]", "Pair<unsigned __int64,float>"),
            ("Box[@array(Int, 4)]", "Box<lilac::array<Int,4>>"),
            ("byte_buffer", "lilac::byte_buffer"),
            ("Holder[@byte_buffer]", "Holder<lilac::byte_buffer>"),
            (".lilac.format_part", "lilac::format_part"),
        ] {
            assert_eq!(spelling(lilac), cpp);
        }
    }
}
