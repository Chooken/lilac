//! The Python file that shows a program's values in lldb, as
//! [`crate::natvis`] does for Windows' debuggers: `lldb.py`, with the
//! program's eithers and the files that show the libraries' types
//! (`link.lldb` in `lilac.toml`) filled in.

use std::fmt::Write as _;
use std::path::PathBuf;

use crate::debug::DebugSources;
use crate::natvis::spelling;
use crate::LirModule;

const TEMPLATE: &str = include_str!("lldb.py");

/// The file for `module`, which loads `files` too. A type goes by the name
/// its debug information has: as C++ on Windows, else as Lilac writes it.
#[must_use]
pub fn text(module: &LirModule, sources: &DebugSources, files: &[PathBuf]) -> String {
    let mut variants = String::from("VARIANTS = {\n");
    let mut layouts: Vec<&String> = module.layouts.keys().collect();
    layouts.sort();
    for layout in layouts {
        let Some(found) = sources.variants(layout) else {
            continue;
        };
        let written = sources.type_name(layout);
        let name = if module.target.os == lilac_target::Os::Windows {
            spelling(written)
        } else {
            written.to_owned()
        };
        let _ = writeln!(variants, "    {}: {{", quoted(&name));
        for variant in found {
            let has_payload = if variant.has_payload { "True" } else { "False" };
            let (number, name) = (variant.number, quoted(&variant.name));
            let _ = writeln!(variants, "        {number}: ({name}, {has_payload}),");
        }
        variants.push_str("    },\n");
    }
    variants.push('}');

    let mut list = String::from("FILES = [\n");
    for file in files {
        let _ = writeln!(list, "    {},", quoted(&file.to_string_lossy()));
    }
    list.push(']');
    TEMPLATE
        .replace("VARIANTS = {}", &variants)
        .replace("FILES = []", &list)
}

/// The name of the file for the program `name`: lldb imports it as a Python
/// module, so it is an identifier.
#[must_use]
pub fn file_name(name: &str) -> String {
    let is_kept = |c: char| c.is_ascii_alphanumeric();
    let word: String = name
        .chars()
        .map(|c| if is_kept(c) { c } else { '_' })
        .collect();
    format!("lilac_{word}.py")
}

/// `text` as a Python string, with `/` in place of a path's `\`, which lldb's
/// commands would read as an escape.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', "/").replace('\'', "\\'"))
}

#[cfg(test)]
mod tests {
    use lilac_span::hash::HashMap;
    use std::path::PathBuf;

    use lilac_target::Target;

    use super::{file_name, text};
    use crate::debug::{DebugSources, DebugVariant};
    use crate::{LirLayout, LirLayoutKind, LirModule};

    #[test]
    fn eithers_and_files_are_filled_in() {
        for (target, name) in [
            ("x86_64-pc-windows-msvc", "'Box<Color>': {"),
            ("x86_64-unknown-linux-gnu", "'Box[Color]': {"),
        ] {
            let mut module = LirModule::new(Target::parse(target).expect("a target"));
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
            let variants = HashMap::from_iter([("Box[Color]".to_owned(), variants)]);
            let sources = DebugSources::default().with_variants(variants);
            let text = text(&module, &sources, &[PathBuf::from("a\\it's.py")]);
            for line in [
                name,
                "0: ('Red', False),",
                "7: ('Custom', True),",
                "'a/it\\'s.py',",
            ] {
                assert!(text.contains(line), "no {line} in:\n{text}");
            }
        }
    }

    #[test]
    fn the_file_is_a_python_module() {
        assert_eq!(file_name("my-game 2"), "lilac_my_game_2.py");
    }
}
