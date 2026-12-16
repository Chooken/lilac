//! The book (`docs/book/`) as a test: every listing that declares `main:`
//! is built as a program of its own, with `Standard` mounted, and run. One
//! with no `using` is built as a project whose `lilac.toml` has the
//! `usings` `lilac init` writes.
//!
//! A listing's fence says what to expect:
//!
//! - ` ```lilac `: it builds and exits 0.
//! - ` ```lilac,fails `: it does not compile (the chapter shows the error).
//! - ` ```lilac,panics `: it exits 101.
//! - ` ```lilac,exits `: it exits 1.
//! - ` ```lilac,ignore `: not checked (C to link, several files, a window
//!   of its own).
//!
//! A ` ```text ` block straight after a listing (only blank lines between)
//! is what it prints, unless its first line is a `$` command: standard
//! output, with standard error after it for one that panics (where the
//! line numbers inside `Standard` do not count). The error of a listing that
//! does not compile holds the block's lines in order, so the chapter may
//! leave some out (`...`). A ` ```text,varies ` block is an example, not
//! compared. Standard input is
//! empty, or the lines of an HTML comment before the fence, `\n` for a
//! newline: `<!-- stdin: 42\n17 -->`.

mod support;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Expect {
    Runs,
    Fails,
    Panics,
    Exits,
}

struct Listing {
    /// `03-common-concepts.md:41`: the chapter and the fence's line.
    place: String,
    code: String,
    expect: Expect,
    stdin: String,
    output: Option<String>,
}

/// The lines of the fence that opens at `lines[at]`, and the index after
/// its closing one.
fn fenced(lines: &[&str], at: usize) -> (String, usize) {
    let length = lines[at + 1..]
        .iter()
        .position(|line| *line == "```")
        .expect("the fence closes");
    let mut text = lines[at + 1..=at + length].join("\n");
    text.push('\n');
    (text, at + length + 2)
}

fn listings(chapter: &Path) -> Vec<Listing> {
    let name = chapter.file_name().unwrap().to_string_lossy().into_owned();
    let text = std::fs::read_to_string(chapter).expect("reads the chapter");
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let Some(tag) = lines[at].strip_prefix("```") else {
            at += 1;
            continue;
        };
        let (code, after) = fenced(&lines, at);
        let expect = match tag {
            "lilac" => Some(Expect::Runs),
            "lilac,fails" => Some(Expect::Fails),
            "lilac,panics" => Some(Expect::Panics),
            "lilac,exits" => Some(Expect::Exits),
            _ => {
                assert!(
                    !tag.starts_with("lilac") || tag == "lilac,ignore",
                    "{name}:{}: unknown fence `{tag}`",
                    at + 1
                );
                None
            }
        };
        if let Some(expect) = expect {
            let is_program = code.lines().any(|line| line.starts_with("main:"));
            if is_program || expect != Expect::Runs {
                let next = (after..lines.len()).find(|&line| !lines[line].trim().is_empty());
                let output = next
                    .filter(|&line| lines[line] == "```text" && !lines[line + 1].starts_with('$'))
                    .map(|line| fenced(&lines, line).0);
                let stdin = at
                    .checked_sub(1)
                    .and_then(|before| lines[before].strip_prefix("<!-- stdin: "))
                    .and_then(|rest| rest.strip_suffix(" -->"))
                    .map(|input| format!("{}\n", input.replace("\\n", "\n")))
                    .unwrap_or_default();
                found.push(Listing {
                    place: format!("{name}:{}", at + 1),
                    code,
                    expect,
                    stdin,
                    output,
                });
            }
        }
        at = after;
    }
    found
}

/// Whether `text` has every line of `expected`, in order. A `...` line
/// stands for lines left out.
fn holds_in_order(text: &str, expected: &str) -> bool {
    let mut lines = text.lines().map(str::trim_end);
    expected
        .lines()
        .map(str::trim_end)
        .filter(|line| *line != "...")
        .all(|wanted| lines.any(|line| line == wanted))
}

/// Output as it is compared: no space at a line's end, and a trace line in
/// `Standard` without its place, which moves with every edit there.
fn comparable(text: &str) -> String {
    let lines = text.lines().map(|line| {
        line.split_once(" (Standard/")
            .map_or(line, |(function, _)| function)
            .trim_end()
    });
    lines.collect::<Vec<_>>().join("\n").trim_end().to_owned()
}

/// The line of the project template that gives every file its `using`s.
fn template_usings() -> &'static str {
    include_str!("../../../templates/project/lilac.toml")
        .lines()
        .find(|line| line.starts_with("usings = "))
        .expect("the template has usings")
}

/// What is wrong with the listing, if anything.
fn check(listing: &Listing, dir: &Path, sysroot: &Path) -> Option<String> {
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    std::fs::create_dir_all(dir).expect("makes the folder");
    std::fs::write(dir.join("main.lilac"), &listing.code).expect("writes the listing");
    let exe = dir.join(format!("main{}", std::env::consts::EXE_SUFFIX));
    let mut build = Command::new(env!("CARGO_BIN_EXE_lilac"));
    build
        .args(["build", "-q", "--build-dir=build", "-o"])
        .arg(&exe)
        .arg(format!("--lib=Standard={}", standard.display()));
    let manifest = dir.join("lilac.toml");
    if listing.code.lines().any(|line| line.starts_with("using ")) {
        let _ = std::fs::remove_file(manifest);
        build.arg("main.lilac");
    } else {
        std::fs::write(manifest, format!("[project]\n{}\n", template_usings()))
            .expect("writes the manifest");
    }
    let build = build
        .current_dir(dir)
        .env("LILAC_SYSROOT", sysroot)
        .output()
        .expect("runs lilac build");
    let errors = String::from_utf8_lossy(&build.stderr).replace("\r\n", "\n");
    let expected = listing.output.as_deref().map(str::trim_end);
    if listing.expect == Expect::Fails {
        if build.status.success() {
            return Some("builds, though the fence says it fails".into());
        }
        return expected
            .filter(|expected| !holds_in_order(&errors, expected))
            .map(|expected| format!("expected the error\n{expected}\nfound\n{errors}"));
    }
    if !build.status.success() {
        return Some(format!("does not build\n{errors}"));
    }
    let mut child = Command::new(&exe)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("runs the program");
    // A program that reads nothing may have ended already.
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(listing.stdin.as_bytes());
    let run = child.wait_with_output().expect("the program ends");
    let mut printed = String::from_utf8_lossy(&run.stdout).into_owned();
    let code = match listing.expect {
        Expect::Panics => {
            printed.push_str(&String::from_utf8_lossy(&run.stderr));
            101
        }
        Expect::Exits => 1,
        Expect::Runs | Expect::Fails => 0,
    };
    if run.status.code() != Some(code) {
        return Some(format!(
            "ended with {}, not {code}\n{printed}{}",
            run.status,
            String::from_utf8_lossy(&run.stderr)
        ));
    }
    expected
        .filter(|expected| comparable(expected) != comparable(&printed))
        .map(|expected| format!("expected\n{expected}\nprinted\n{printed}"))
}

#[test]
fn the_books_listings_build_and_run() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let book = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/book");
    let mut chapters: Vec<PathBuf> = std::fs::read_dir(&book)
        .expect("reads docs/book")
        .map(|entry| entry.expect("reads docs/book").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .collect();
    chapters.sort();
    let found: Vec<(usize, Listing)> = chapters
        .iter()
        .flat_map(|chapter| listings(chapter))
        .enumerate()
        .collect();
    assert!(found.len() > 80, "only {} listings found", found.len());
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("book");
    let problems: Vec<String> = support::parallel(&found, |(index, listing)| {
        check(listing, &scratch.join(index.to_string()), &sysroot)
            .map(|problem| format!("{}: {problem}", listing.place))
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(
        problems.is_empty(),
        "{} of {} listings are wrong:\n\n{}",
        problems.len(),
        found.len(),
        problems.join("\n\n")
    );
}
