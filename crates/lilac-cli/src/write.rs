//! Writing changed source files, each whole or not at all.

use std::io;
use std::path::{Path, PathBuf};

/// A file whose text changes.
pub struct Rewrite<'a> {
    pub path: &'a Path,
    /// What it was read as: nothing is written when it is something else by now.
    pub before: Option<&'a str>,
    pub after: &'a str,
}

/// Writes `files`: first each beside its file, then, once all are there, each in
/// its file's place, so no file is ever half written.
pub fn write_all<'a>(files: impl IntoIterator<Item = Rewrite<'a>>) -> Result<(), String> {
    let mut beside = Vec::new();
    let written = files.into_iter().try_for_each(|file| {
        beside.push(write_beside(&file)?);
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

/// Writes the new text to a new file beside the old one. Returns the two, the old one with
/// its links followed, so that a link stays one.
fn write_beside(file: &Rewrite) -> Result<(PathBuf, PathBuf), String> {
    let shown = file.path.display();
    let failed = |error: io::Error| format!("cannot write {shown}: {error}");
    let target = std::fs::canonicalize(file.path).map_err(failed)?;
    if std::fs::read_to_string(&target).ok().as_deref() != file.before {
        return Err(format!(
            "{shown} changed in the meantime; nothing was written"
        ));
    }
    let permissions = std::fs::metadata(&target).map_err(failed)?.permissions();
    if permissions.readonly() {
        return Err(format!("{shown} is read-only; nothing was written"));
    }

    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(format!(".new-{}", std::process::id()));
    let temporary = target.with_file_name(name);
    let written = std::fs::write(&temporary, file.after)
        .and_then(|()| std::fs::set_permissions(&temporary, permissions));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(failed(error));
    }
    Ok((temporary, target))
}
