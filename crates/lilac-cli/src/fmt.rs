//! `lilac fmt`: lays out the project's own files. The style is `lilac-format`'s.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use lilac_driver::Session;
use lilac_format::Problem;
use lilac_span::parallel;

use crate::fix::counted;
use crate::write::{write_all, Rewrite};
use crate::Common;

/// The flags of [`crate::parse_common`] that say nothing about a layout.
const FLAGS: [&str; 5] = ["--check", "-q", "--quiet", "--error-format=", "--color="];

pub fn cmd_fmt(args: &[String]) -> ExitCode {
    let takes =
        |arg: &String| !arg.starts_with('-') || FLAGS.iter().any(|flag| arg.starts_with(flag));
    if let Some(arg) = args.iter().find(|arg| !takes(arg)) {
        eprintln!("{}", crate::unknown_flag(arg));
        return ExitCode::from(2);
    }
    let result = crate::parse_common(args, true).and_then(fmt);
    result.unwrap_or_else(|code| code)
}

/// A file and what it becomes.
struct Laid {
    path: PathBuf,
    text: String,
    result: Result<String, Problem>,
}

/// What is not the project's own.
struct Others {
    folders: Vec<PathBuf>,
    /// Whether a folder with a `lilac.toml` is one: another project in a project has its own
    /// turn, where a folder that is none may be full of them.
    has_projects: bool,
}

fn fmt(mut common: Common) -> Result<ExitCode, ExitCode> {
    let given = PathBuf::from(&common.file);
    let is_one = given.is_file();
    let (settings, _) = common.configure()?;
    let mut paths = Vec::new();
    if is_one {
        paths.push(given);
    } else {
        let libraries = settings.libraries.iter().map(|(_, folder)| folder);
        let others = libraries.chain(&settings.build_dir);
        let others = Others {
            folders: others.filter_map(|path| path.canonicalize().ok()).collect(),
            has_projects: given.join(lilac_manifest::MANIFEST_FILE).is_file(),
        };
        find(&given, &others, &mut paths).map_err(|problem| {
            eprintln!("error: {problem}");
            ExitCode::from(1)
        })?;
    }

    let mut files = Vec::new();
    for path in paths {
        let text = std::fs::read_to_string(&path).map_err(|error| {
            eprintln!("error: cannot read {}: {error}", path.display());
            ExitCode::from(1)
        })?;
        if !lilac_format::is_generated(&text) {
            let file = common
                .session
                .source_map
                .add_file(&path.display().to_string(), &text);
            files.push((path, text, file));
        } else if is_one && !common.quiet() {
            println!(
                "{} says that a program wrote it, so it stays",
                path.display()
            );
        }
    }
    let results = parallel::each(
        files.len(),
        || (),
        |(), index| {
            let (_, text, file) = &files[index];
            lilac_format::format(text, *file)
        },
    );
    let files = files.into_iter().zip(results);
    let laid = files.map(|((path, text, _), result)| Laid { path, text, result });
    finish(&mut common, &laid.collect::<Vec<_>>())
}

/// Adds the `.lilac` files under `folder` to `files`, in order: not those of a build or of
/// `others`.
fn find(folder: &Path, others: &Others, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let failed = |error| format!("cannot read {}: {error}", folder.display());
    let entries = std::fs::read_dir(folder).map_err(failed)?;
    let mut entries = entries.collect::<Result<Vec<_>, _>>().map_err(failed)?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let is_project = folder.join(lilac_manifest::MANIFEST_FILE).is_file();
    for entry in entries {
        let kind = entry.file_type().map_err(failed)?;
        let path = entry.path();
        let name = entry.file_name();
        if kind.is_dir() {
            let is_hidden = name.to_string_lossy().starts_with('.');
            let is_build = is_project && name == "build";
            let is_other = path
                .canonicalize()
                .is_ok_and(|path| others.folders.contains(&path));
            let is_nested = path.join(lilac_manifest::MANIFEST_FILE).is_file();
            if !(is_hidden || is_build || is_other || others.has_projects && is_nested) {
                find(&path, others, files)?;
            }
        } else if path.extension().is_some_and(|ending| ending == "lilac") && path.is_file() {
            files.push(path);
        }
    }
    Ok(())
}

/// Writes what changed, or says what would, and reports the files that stay as they are
/// for a mistake.
fn finish(common: &mut Common, files: &[Laid]) -> Result<ExitCode, ExitCode> {
    let changed: Vec<(&Laid, &String)> = files
        .iter()
        .filter_map(|file| Some((file, file.result.as_ref().ok()?)))
        .filter(|(file, result)| file.text != **result)
        .collect();
    if !common.check_only {
        let rewrites = changed.iter().map(|(file, result)| Rewrite {
            path: &file.path,
            before: Some(&file.text),
            after: result,
        });
        write_all(rewrites).map_err(|problem| {
            eprintln!("error: {problem}");
            ExitCode::from(1)
        })?;
    }

    let is_quiet = common.quiet();
    if !is_quiet {
        for (file, result) in &changed {
            println!(
                "{}:{}",
                file.path.display(),
                first_change(&file.text, result)
            );
        }
        let count = counted(files.len(), "file");
        match (changed.len(), common.check_only) {
            (0, _) => println!("nothing to lay out in {count}"),
            (some, true) => println!("would lay out {some} of {count}"),
            (some, false) => println!("laid out {some} of {count}"),
        }
    }
    let has_failed = report_problems(&mut common.session, files, is_quiet);
    let has_work = common.check_only && !changed.is_empty();
    Ok(ExitCode::from(u8::from(has_failed || has_work)))
}

/// The first line that is another one in `after`.
fn first_change(before: &str, after: &str) -> usize {
    let same = before
        .lines()
        .zip(after.lines())
        .take_while(|(a, b)| a == b);
    same.count() + 1
}

/// Prints why files stay as they are. `false` when none do.
fn report_problems(session: &mut Session, files: &[Laid], is_quiet: bool) -> bool {
    let mut has_failed = false;
    for file in files {
        match &file.result {
            Ok(_) => continue,
            Err(Problem::Unparsed(errors)) => {
                for error in errors {
                    session.diags.emit(error.clone());
                }
            }
            Err(Problem::Changed(why)) => eprintln!(
                "error: {} stays as it is, for a mistake in `lilac fmt`: {why}",
                file.path.display()
            ),
        }
        has_failed = true;
    }
    if session.diags.has_errors() {
        crate::print_diagnostics(session, is_quiet);
    }
    has_failed
}
