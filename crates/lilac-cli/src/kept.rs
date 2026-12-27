//! The object files a build keeps for the next one (`docs/roadmap-done.md` 22.3).
//! Beside them, `<name>.kept` says what each was made from and what is in it, so a
//! part of the program whose code is as before is not written again, and a
//! file something else changed, or a power cut left half written, is.

use std::path::{Path, PathBuf};

use lilac_codegen::{MadeFrom, Object, Origin};
use lilac_span::hash::fingerprint;

use crate::build::{part_path, write_file};

/// The objects of the last build, as its record tells them.
pub struct KeptObjects {
    /// The first object's path, which the others' come from.
    object: PathBuf,
    /// By number: what each was made from, and its contents' fingerprint.
    known: Vec<Option<(Origin, u128)>>,
}

impl KeptObjects {
    /// Reads the record beside `object`. One another compiler wrote, or that
    /// cannot be read whole, knows of none.
    pub fn read(object: &Path) -> Self {
        let text = std::fs::read_to_string(record_path(object)).unwrap_or_default();
        Self {
            object: object.to_path_buf(),
            known: parse(&text, &compiler()).unwrap_or_default(),
        }
    }

    /// The origin of object `index`, when it was made `from` that and is still
    /// whole.
    pub fn find(&self, index: usize, from: MadeFrom) -> Option<Origin> {
        let (origin, contents) = (*self.known.get(index)?)?;
        let is_same = match from {
            MadeFrom::Reads(reads) => origin.reads == Some(reads),
            MadeFrom::Code(code) => origin.code == code,
        };
        if !is_same {
            return None;
        }

        let bytes = std::fs::read(part_path(&self.object, index)).ok()?;
        (fingerprint(&bytes) == contents).then_some(origin)
    }

    /// Writes the new ones of `objects` and the record, and gives the paths of
    /// all.
    pub fn write(mut self, objects: Vec<Object>) -> Result<Vec<PathBuf>, String> {
        self.known.resize(objects.len(), None);
        let mut paths = Vec::new();
        for (index, object) in objects.into_iter().enumerate() {
            let path = part_path(&self.object, index);
            match object {
                Object::Written(bytes, origin) => {
                    write_file(&path, &bytes)?;
                    self.known[index] = origin.map(|origin| (origin, fingerprint(&bytes)));
                }
                Object::Kept(origin) => {
                    let known = self.known[index].iter_mut();
                    known.for_each(|(known, _)| *known = origin);
                }
            }
            paths.push(path);
        }

        if self.known.iter().all(Option::is_none) {
            return Ok(paths);
        }
        let record = record(&self.known, &compiler());
        write_file(&record_path(&self.object), record.as_bytes())?;
        Ok(paths)
    }
}

/// The record beside `object`.
fn record_path(object: &Path) -> PathBuf {
    object.with_extension("kept")
}

/// The record of `known`, written by `compiler`: a line for each object.
fn record(known: &[Option<(Origin, u128)>], compiler: &str) -> String {
    let mut text = format!("{compiler}\n");
    for object in known {
        let line = object.map_or_else(
            || "-\n".to_owned(),
            |(origin, contents)| {
                let reads = origin
                    .reads
                    .map_or("-".to_owned(), |reads| format!("{reads:x}"));
                format!("{reads} {:x} {contents:x}\n", origin.code)
            },
        );
        text.push_str(&line);
    }
    seal(&text)
}

/// `text`, which ends its last line, and a line with its fingerprint after it.
pub fn seal(text: &str) -> String {
    let whole = fingerprint(text.as_bytes());
    format!("{text}{whole:x}\n")
}

/// What [`seal`] was given, when all of it is there.
pub fn unseal(sealed: &str) -> Option<&str> {
    let lines = sealed.strip_suffix('\n')?;
    let (text, whole) = lines.split_at(lines.rfind('\n')? + 1);
    let is_whole = number(whole) == Some(fingerprint(text.as_bytes()));
    is_whole.then_some(text)
}

pub fn number(text: &str) -> Option<u128> {
    u128::from_str_radix(text, 16).ok()
}

/// What the record `text` says, when `compiler` wrote it and it is whole.
fn parse(text: &str, compiler: &str) -> Option<Vec<Option<(Origin, u128)>>> {
    let objects = unseal(text)?.strip_prefix(compiler)?.strip_prefix('\n')?;
    let known = objects.lines().map(|line| {
        let (reads, rest) = line.split_once(' ')?;
        let (code, contents) = rest.split_once(' ')?;
        let origin = Origin {
            reads: number(reads),
            code: number(code)?,
        };
        Some((origin, number(contents)?))
    });
    Some(known.collect())
}

/// Which compiler this is: its version, and the size and age of its file, since
/// one still being worked on keeps its version.
pub fn compiler() -> String {
    let file = std::env::current_exe().and_then(std::fs::metadata).ok();
    let size = file.as_ref().map_or(0, std::fs::Metadata::len);
    let changed = file.and_then(|file| file.modified().ok());
    let changed = changed.and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
    let changed = changed.unwrap_or_default().as_nanos();
    format!("lilac {} {size} {changed}", env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back() {
        let origin = |reads, code| Origin { reads, code };
        let known = vec![
            Some((origin(None, 7), 9)),
            None,
            Some((origin(Some(3), u128::MAX), 0)),
        ];
        let text = record(&known, "lilac 1");
        assert_eq!(parse(&text, "lilac 1"), Some(known));
        assert_eq!(parse(&text, "lilac 2"), None, "another compiler's");
    }

    #[test]
    fn a_broken_record_says_nothing() {
        let text = record(
            &[Some((
                Origin {
                    reads: Some(0x9abc),
                    code: 0x1234,
                },
                0x5678,
            ))],
            "lilac 1",
        );
        for cut in 0..text.len() {
            assert_eq!(parse(&text[..cut], "lilac 1"), None, "cut at {cut}");
        }
        let zeros = "\0".repeat(text.len());
        assert_eq!(parse(&zeros, "lilac 1"), None);
        assert_eq!(parse(&text.replace("1234", "1235"), "lilac 1"), None);
    }
}
