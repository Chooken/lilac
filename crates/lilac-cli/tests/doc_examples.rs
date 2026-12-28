//! The examples in `Standard`'s `///` docs, as a test: each one compiles, so
//! none goes on showing what the library no longer has.
//!
//! An example is a block of Lilac in a doc, fenced or indented. It is a piece
//! of a program: its declarations go at the top level, and its statements in
//! `main`. A `{ ... }` stands for code left out, and may stand for a value too.
//!
//! What it uses from the program around it (`file`, `Person`) comes from
//! `tests/doc_context/<the library's file>`, a program with an `// example`
//! line at the end of `main` where the statements go. A file with no context there gets
//! [`PLAIN`].

mod support;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The program around an example that needs nothing.
const PLAIN: &str = "\
using Standard
using Standard.Collections
using Standard.Io
using Standard.Math

main: function () nothing {
    // example
}
";

/// The words a declaration's right side starts with.
const DECLARATIONS: [&str; 10] = [
    "function",
    "structure",
    "either",
    "alias",
    "scoped structure",
    "exclusive scoped structure",
    "tagless either",
    "export function",
    "assembly function",
    "thread_local",
];

struct Example {
    /// The library's file, from `lib/Standard`, with `/`.
    file: String,
    line: usize,
    code: String,
}

fn lilac_files(folder: &Path, files: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(folder).expect("reads the folder");
    let mut entries: Vec<PathBuf> = entries
        .map(|entry| entry.expect("reads the entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            lilac_files(&path, files);
        } else if path.extension().is_some_and(|kind| kind == "lilac") {
            files.push(path);
        }
    }
}

/// The text of a `///` line, or `None`.
fn doc_text(line: &str) -> Option<&str> {
    let text = line.trim_start().strip_prefix("///")?;
    Some(text.strip_prefix(' ').unwrap_or(text))
}

/// The examples in `text`, the library's `file`.
fn examples(file: &str, text: &str) -> Vec<Example> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let line = at + 1;
        let mut code = String::new();
        let is_first = at == 0 || doc_text(lines[at - 1]).is_none_or(str::is_empty);
        match doc_text(lines[at]) {
            Some(text) if text.starts_with("```") => {
                at += 1;
                while let Some(text) = lines.get(at).and_then(|line| doc_text(line)) {
                    at += 1;
                    if text.starts_with("```") {
                        break;
                    }
                    let _ = writeln!(code, "{text}");
                }
                if !matches!(text.trim(), "```" | "```lilac") {
                    continue;
                }
            }
            Some(text) if is_first && text.starts_with("    ") => {
                while let Some(text) = lines.get(at).and_then(|line| doc_text(line)) {
                    if !text.is_empty() && !text.starts_with("    ") {
                        break;
                    }
                    let _ = writeln!(code, "{}", text.get(4..).unwrap_or(""));
                    at += 1;
                }
            }
            _ => {
                at += 1;
                continue;
            }
        }
        found.push(Example {
            file: file.to_owned(),
            line,
            code,
        });
    }
    found
}

/// `code` in the pieces that start at its left edge, each until its brackets
/// close.
fn pieces(code: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut piece = String::new();
    let mut depth = 0i32;
    for line in code.lines() {
        if line.trim().is_empty() && depth == 0 {
            continue;
        }
        let _ = writeln!(piece, "{line}");
        let code = line.split("//").next().unwrap_or("");
        for letter in code.chars() {
            match letter {
                '{' | '(' | '[' => depth += 1,
                '}' | ')' | ']' => depth -= 1,
                _ => {}
            }
        }
        if depth == 0 {
            found.push(std::mem::take(&mut piece));
        }
    }
    assert!(piece.is_empty(), "the brackets don't close:\n{code}");
    found
}

/// Whether `piece` declares something that lives at the top level.
fn is_declaration(piece: &str) -> bool {
    if piece.starts_with("using ") || piece.starts_with("test \"") {
        return true;
    }
    // What a generic takes may have a type of its own: `total[N: Int]: …`.
    let colon = piece.find(": ").unwrap_or(piece.len());
    let split = if piece[..colon].contains('[') {
        piece.split_once("]: ")
    } else {
        piece.split_once(": ")
    };
    let Some((name, rest)) = split else {
        return false;
    };
    let is_constant = name.chars().all(|c| c.is_ascii_uppercase() || c == '_');
    is_constant || DECLARATIONS.iter().any(|word| rest.starts_with(word))
}

/// The program that `example` is a piece of.
fn program(example: &Example, context: &str) -> String {
    let code = example.code.replace("{ ... }", "{ @trap() }");
    let pieces = pieces(&code);
    // A variable that a function after it uses is a global.
    let last_function = pieces
        .iter()
        .rposition(|piece| is_declaration(piece) && piece.contains(": function"))
        .filter(|&last| !pieces[last].contains(": structure"));
    let mut declarations = String::new();
    let mut statements = String::new();
    for (index, piece) in pieces.iter().enumerate() {
        let is_global = last_function.is_some_and(|last| index < last)
            && piece.split_once(": ").is_some_and(|(name, _)| {
                name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
        if is_global || is_declaration(piece) {
            declarations.push_str(piece);
        } else {
            statements.push_str(piece);
        }
    }
    let (around, body) = context
        .split_once("main: function () nothing {\n")
        .expect("the context has a `main`");
    let body = body
        .strip_suffix("    // example\n}\n")
        .expect("the context ends with `// example`");
    // What the example declares itself, it does not take from around it.
    let mut whole = String::new();
    for piece in self::pieces(around) {
        if !declares(&declarations, &piece) {
            whole.push_str(&piece);
        }
    }
    whole.push_str("main: function () nothing {\n");
    for line in body.lines() {
        if !declares(&statements, line.trim_start()) {
            let _ = writeln!(whole, "{line}");
        }
    }
    format!("{whole}{statements}}}\n{declarations}")
}

/// Whether `code` declares the name that `piece` does.
fn declares(code: &str, piece: &str) -> bool {
    let Some((name, _)) = piece.split_once(": ") else {
        return false;
    };
    let is_name = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let named = format!("{name}: ");
    is_name
        && code
            .lines()
            .any(|line| line.starts_with(&named) || line.contains(&format!(", {named}")))
}

/// What is wrong with the example, if anything.
fn check(example: &Example, file: &Path) -> Option<String> {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/doc_context");
    let context = std::fs::read_to_string(tests.join(&example.file))
        .map_or_else(|_| PLAIN.to_owned(), |text| text.replace("\r\n", "\n"));
    std::fs::write(file, program(example, &context)).expect("writes the program");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["check", "--target=host"])
        .arg(format!("--lib=Standard={}", standard.display()))
        .arg(file)
        .env("NO_COLOR", "1")
        .output()
        .expect("runs lilac");
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    (!out.status.success()).then(|| {
        format!(
            "{}:{}: does not compile\n{text}",
            example.file, example.line
        )
    })
}

#[test]
fn the_examples_in_standards_docs_compile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let mut files = Vec::new();
    lilac_files(&root, &mut files);
    let mut found = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path).expect("reads the file");
        let name = path.strip_prefix(&root).expect("is inside");
        let name = name.to_string_lossy().replace('\\', "/");
        found.extend(examples(&name, &text));
    }
    assert!(found.len() > 40, "only {} examples found", found.len());
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("doc_examples");
    std::fs::create_dir_all(&scratch).expect("makes the folder");
    let numbered: Vec<(usize, Example)> = found.into_iter().enumerate().collect();
    let problems: Vec<String> = support::parallel(&numbered, |(index, example)| {
        check(example, &scratch.join(format!("example{index}.lilac")))
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(
        problems.is_empty(),
        "{} of {} examples are wrong:\n\n{}",
        problems.len(),
        numbered.len(),
        problems.join("\n\n")
    );
}
