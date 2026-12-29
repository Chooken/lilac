//! `lilac fix`: makes every fix the compiler is sure of in the project's own
//! files, compiling again after each round of them, since one error hides
//! others. The rounds are in memory: files are written once, at the end.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use lilac_driver::{Fix, Keep, Session};
use lilac_error::edits::{self, Edit};
use lilac_module::Fs;
use lilac_span::Span;

use crate::{Common, StdFs};

/// The most rounds of fixes one run makes. A round finds what the one before it hid,
/// which is seldom more than a few deep.
const MOST_ROUNDS: usize = 32;

pub fn cmd_fix(args: &[String]) -> ExitCode {
    let common = match crate::parse_common(args, true) {
        Ok(common) => common,
        Err(code) => return code,
    };
    match fix(args, &common) {
        Ok(code) | Err(code) => code,
    }
}

fn fix(args: &[String], common: &Common) -> Result<ExitCode, ExitCode> {
    let mut rounds = Rounds::default();
    let mut round = 0;
    let last = loop {
        let compiled = Compiled::new(args, &rounds.now.texts, Keep::Partial)?;
        rounds.judge(&compiled.session);
        if round == MOST_ROUNDS || !rounds.apply(&compiled) {
            break compiled;
        }
        round += 1;
    };

    // Errors are shown as `lilac check` shows them, which leaves out those
    // that are only there because a file does not parse.
    let took_back = rounds.now.made.len() - rounds.kept.made.len();
    let last = if took_back == 0 && !last.session.diags.has_errors() {
        last
    } else {
        Compiled::new(args, &rounds.kept.texts, Keep::Nothing)?
    };

    let kept = &rounds.kept;
    if !common.check_only {
        write_all(&kept.texts, &rounds.originals).map_err(|problem| {
            eprintln!("error: {problem}");
            ExitCode::from(1)
        })?;
    }
    if !common.quiet() {
        print_made(kept, &rounds.originals, common.check_only);
    }
    print_left(&last, common, took_back, &rounds);
    if round == MOST_ROUNDS {
        eprintln!(
            "note: stopped after {MOST_ROUNDS} rounds of fixes; running it again may find more"
        );
    }

    let has_work = common.check_only && !kept.made.is_empty();
    if last.session.diags.has_errors() || has_work {
        return Ok(ExitCode::from(1));
    }
    Ok(ExitCode::SUCCESS)
}

/// One compile of the project, with some of its files' texts replaced.
struct Compiled {
    session: Session,
    /// The file argument, which is then the only file that changes.
    only: Option<PathBuf>,
}

impl Compiled {
    fn new(
        args: &[String],
        texts: &BTreeMap<PathBuf, String>,
        keep: Keep,
    ) -> Result<Self, ExitCode> {
        let mut common = crate::parse_common(args, true)?;
        let (_, input) = common.configure()?;
        let mut session = common.session;
        session.config.check_arms = true;
        session.config.keep_analysis = keep;

        let mut fs = EditedFs { texts };
        // What fails is in the session's diagnostics.
        let _ = crate::compile_input(&mut session, &input, &mut fs, None)?;
        let only = (!crate::is_dir(&input)).then_some(input);
        Ok(Self { session, only })
    }

    /// The sure fixes, by the file they are in.
    fn fixes(&self) -> BTreeMap<&Path, Vec<Fix>> {
        let mut by_file: BTreeMap<&Path, Vec<Fix>> = BTreeMap::new();
        for fix in self.session.sure_fixes() {
            let mut files = self.session.project_files().iter();
            let file = files.find(|(file, _)| *file == fix.suggestion.span.file);
            let Some((_, path)) = file else {
                continue;
            };
            if self.only.as_ref().is_none_or(|only| only == path) {
                by_file.entry(path).or_default().push(fix);
            }
        }
        by_file
    }
}

/// The disk, with the files that have changed so far as they are now.
struct EditedFs<'a> {
    texts: &'a BTreeMap<PathBuf, String>,
}

impl Fs for EditedFs<'_> {
    fn read(&mut self, path: &Path) -> io::Result<String> {
        match self.texts.get(path) {
            Some(text) => Ok(text.clone()),
            None => StdFs.read(path),
        }
    }

    fn read_bytes(&mut self, path: &Path) -> io::Result<Vec<u8>> {
        match self.texts.get(path) {
            Some(text) => Ok(text.clone().into_bytes()),
            None => StdFs.read_bytes(path),
        }
    }

    fn list_dir(&mut self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        StdFs.list_dir(dir)
    }

    fn canonicalize(&mut self, path: &Path) -> io::Result<PathBuf> {
        StdFs.canonicalize(path)
    }
}

/// A changed file before the first round.
struct Original {
    /// As diagnostics name it.
    name: String,
    text: String,
}

/// A fix that was made: where it was in the original text, and what it says.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Made {
    path: PathBuf,
    at: usize,
    help: String,
}

/// The files as some rounds left them.
#[derive(Clone, Default)]
struct State {
    /// Those that changed.
    texts: BTreeMap<PathBuf, String>,
    made: Vec<Made>,
    errors: usize,
}

#[derive(Default)]
struct Rounds {
    originals: BTreeMap<PathBuf, Original>,
    /// Each round's edits to each file, to follow a place back.
    edits: BTreeMap<PathBuf, Vec<Vec<Edit>>>,
    now: State,
    /// The last state that was no worse than the first.
    kept: State,
    /// The first state's errors, and those of them in how files are written.
    first: Option<(usize, usize)>,
}

impl Rounds {
    /// Counts the errors of the files as they are now, and keeps the files so when
    /// there are no more than at first: a fix that makes more is a mistake.
    fn judge(&mut self, session: &Session) {
        let found = (session.diags.error_count(), session.syntax_error_count());
        let first = *self.first.get_or_insert(found);
        self.now.errors = found.0;
        if found.0 <= first.0 && found.1 <= first.1 {
            self.kept = self.now.clone();
        }
    }

    /// Makes the fixes `compiled` offers. `false` when there are none.
    fn apply(&mut self, compiled: &Compiled) -> bool {
        let mut has_changed = false;
        for (path, fixes) in compiled.fixes() {
            let file = fixes[0].suggestion.span.file;
            let Some(source) = compiled.session.source_map.file(file) else {
                continue;
            };

            let fixes = self.new_ones(path, fixes);
            let chosen = edits::together(&source.src, fixes.iter().map(|fix| &fix.suggestion));
            if chosen.is_empty() {
                continue;
            }

            self.originals
                .entry(path.to_owned())
                .or_insert_with(|| Original {
                    name: source.name.clone(),
                    text: source.src.clone(),
                });
            for edit in &chosen {
                let fix = &fixes[edit.fix];
                self.now.made.push(Made {
                    path: path.to_owned(),
                    at: self.original_place(path, fix.suggestion.span),
                    help: fix.help.clone(),
                });
            }
            let text = edits::apply(&source.src, &chosen);
            self.now.texts.insert(path.to_owned(), text);
            self.edits.entry(path.to_owned()).or_default().push(chosen);
            has_changed = true;
        }
        has_changed
    }

    /// `fixes` without those made before: asked for again, one did not help.
    fn new_ones(&self, path: &Path, mut fixes: Vec<Fix>) -> Vec<Fix> {
        fixes.retain(|fix| {
            let at = self.original_place(path, fix.suggestion.span);
            let mut made = self.now.made.iter();
            !made.any(|made| made.path == path && made.at == at && made.help == fix.help)
        });
        fixes
    }

    /// Where `span`, a place in `path` as it is now, starts in the original.
    fn original_place(&self, path: &Path, span: Span) -> usize {
        let rounds = self.edits.get(path).into_iter().flatten().rev();
        rounds.fold(span.lo.0 as usize, |at, round| edits::before(round, at))
    }
}

/// Writes `texts`: first each beside its file, then, once all are there, each in
/// its file's place, so no file is ever half written.
fn write_all(
    texts: &BTreeMap<PathBuf, String>,
    originals: &BTreeMap<PathBuf, Original>,
) -> Result<(), String> {
    let mut beside = Vec::new();
    let written = texts.iter().try_for_each(|(path, text)| {
        let original = originals.get(path).map(|original| original.text.as_str());
        beside.push(write_beside(path, text, original)?);
        Ok(())
    });
    let written = written.and_then(|()| {
        beside.iter().try_for_each(|(temporary, target)| {
            std::fs::rename(temporary, target)
                .map_err(|error| format!("cannot write {}: {error}", target.display()))
        })
    });
    if written.is_err() {
        for (temporary, _) in &beside {
            // Those already in place are gone from here.
            let _ = std::fs::remove_file(temporary);
        }
    }
    written
}

/// Writes `text` to a new file beside `path`. Returns the two, `path` with its links
/// followed, so that a link stays one.
fn write_beside(
    path: &Path,
    text: &str,
    original: Option<&str>,
) -> Result<(PathBuf, PathBuf), String> {
    let shown = path.display();
    let failed = |error: io::Error| format!("cannot write {shown}: {error}");
    let target = std::fs::canonicalize(path).map_err(failed)?;
    if std::fs::read_to_string(&target).ok().as_deref() != original {
        return Err(format!(
            "{shown} changed while it was being fixed; nothing was written"
        ));
    }
    let permissions = std::fs::metadata(&target).map_err(failed)?.permissions();
    if permissions.readonly() {
        return Err(format!("{shown} is read-only; nothing was written"));
    }

    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(format!(".fix-{}", std::process::id()));
    let temporary = target.with_file_name(name);
    let written = std::fs::write(&temporary, text)
        .and_then(|()| std::fs::set_permissions(&temporary, permissions));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(failed(error));
    }
    Ok((temporary, target))
}

/// Prints a line for each fix, by its place before any was made, then how many.
fn print_made(state: &State, originals: &BTreeMap<PathBuf, Original>, is_check: bool) {
    let mut sources = lilac_span::SourceMap::new();
    let mut files = BTreeMap::new();
    for (path, original) in originals {
        files.insert(path, sources.add_file(&original.name, &original.text));
    }
    let mut made: Vec<&Made> = state.made.iter().collect();
    made.sort();
    for made in made {
        let at = u32::try_from(made.at).unwrap_or(u32::MAX);
        let place = files.get(&made.path).and_then(|file| {
            // `location` has none for an empty place at a file's start.
            sources.line_col(Span::new(at, at, *file))
        });
        let (line, column) = place.unwrap_or_default();
        let name = &originals[&made.path].name;
        println!("{name}:{line}:{column}: {}", made.help);
    }

    let verb = if is_check { "would fix" } else { "fixed" };
    match state.made.len() {
        0 => println!("nothing to fix"),
        count => println!(
            "{verb} {} in {}",
            counted(count, "place"),
            counted(state.texts.len(), "file")
        ),
    }
}

/// Prints the errors that are left, and says when fixes were taken back.
fn print_left(last: &Compiled, common: &Common, took_back: usize, rounds: &Rounds) {
    let session = &last.session;
    let errors = session.diags.error_count();
    if errors > 0 && !common.quiet() {
        let when = if common.check_only && !rounds.kept.made.is_empty() {
            " would be left, as the files would be then"
        } else if last.only.is_some() || took_back > 0 {
            // Another file's may have one.
            " left"
        } else {
            " left, which `lilac fix` has no sure fix for"
        };
        println!("{}{when}", counted(errors, "error"));
    }
    crate::print_diagnostics(session, common.quiet());
    if took_back > 0 {
        eprintln!(
            "note: {} more taken back: the program had {} with them, and {} without",
            counted(took_back, "fix"),
            counted(rounds.now.errors, "error"),
            counted(rounds.kept.errors, "error"),
        );
    }
}

/// `1 file`, `2 files`.
fn counted(count: usize, noun: &str) -> String {
    match (count, noun) {
        (1, _) => format!("1 {noun}"),
        (_, "fix") => format!("{count} fixes"),
        _ => format!("{count} {noun}s"),
    }
}
