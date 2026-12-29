//! Which tests passed, and what each one's answer depended on
//! (`docs/roadmap-done.md` 23.1): a test whose number is as it was passes again, so
//! `lilac test` need not run it. The record is `<name>.passed`, beside the
//! object files.

use std::path::{Path, PathBuf};

use lilac_driver::TestInfo;
use lilac_manifest::Settings;
use lilac_span::hash::{Fingerprint, HashMap};

use crate::build::{write_file, Built};
use crate::kept::{compiler, number, seal, unseal};

/// A test's namespace and name.
type Title = (String, String);

/// The tests that passed, by how the program was made.
pub struct Passed {
    path: PathBuf,
    /// Everything that made the program but its code.
    key: u128,
    tests: HashMap<Title, u128>,
}

impl Passed {
    /// Reads the record beside `object`. One of a program made another way
    /// knows of none.
    pub fn read(object: &Path, key: u128) -> Self {
        let path = object.with_extension("passed");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        Self {
            path,
            key,
            tests: parse(&text, key).unwrap_or_default(),
        }
    }

    /// Whether `test` passed when all it reaches was as it is now.
    pub fn has(&self, test: &TestInfo) -> bool {
        inputs(test).is_some_and(|inputs| self.tests.get(&title(test)) == Some(&inputs))
    }

    /// Notes how `test` ended.
    pub fn note(&mut self, test: &TestInfo, passed: bool) {
        match inputs(test).filter(|_| passed) {
            Some(inputs) => self.tests.insert(title(test), inputs),
            None => self.tests.remove(&title(test)),
        };
    }

    /// Writes the record, of the tests there still are. One that cannot be
    /// written only costs the next run its time.
    pub fn write(mut self, tests: &[TestInfo]) {
        let there: std::collections::HashSet<Title> = tests.iter().map(title).collect();
        self.tests.retain(|title, _| there.contains(title));
        let _ = write_file(&self.path, record(&self.tests, self.key).as_bytes());
    }
}

fn title(test: &TestInfo) -> Title {
    (test.namespace.clone(), test.name.clone())
}

fn inputs(test: &TestInfo) -> Option<u128> {
    match test.inputs {
        Some(lilac_driver::TestInputs::Program(inputs)) => Some(inputs),
        _ => None,
    }
}

/// Everything that made `built` but its code: the compiler, the settings, and what
/// is in the files the linker was given.
pub fn key(built: &Built) -> u128 {
    let config = &built.session.config;
    let mut whole = Fingerprint::default();
    let mut add = |text: &str| whole.add(text.as_bytes());
    add(&compiler());
    // What these say is in the code, or no part of a test.
    let settings = Settings {
        usings: None,
        imports: Vec::new(),
        test: None,
        renamed: None,
        ..built.settings.clone()
    };
    add(&format!("{settings:?}"));
    add(&format!(
        "{:?} {:?} {:?} {:?} {} {} {}",
        config.target,
        config.cpu.features(config.target.arch),
        config.optimize,
        config.entry,
        config.checks_overflow(),
        config.stack_traces,
        config.debug_info,
    ));

    let dir = settings.manifest_dir.as_deref().unwrap_or(Path::new("."));
    let files = settings.link_args.iter().map(|arg| dir.join(arg));
    for file in files.chain(settings.link_script) {
        whole.add(&std::fs::read(file).unwrap_or_default());
    }
    whole.finish()
}

/// A line for each test: its number, namespace and name.
fn record(tests: &HashMap<Title, u128>, key: u128) -> String {
    let mut lines: Vec<String> = tests
        .iter()
        .map(|((namespace, name), inputs)| format!("{inputs:x} {namespace} {name}\n"))
        .collect();
    lines.sort();
    seal(&format!("{key:x}\n{}", lines.concat()))
}

/// What the record `text` says, when it is whole and of a program made as `key`
/// says.
fn parse(text: &str, key: u128) -> Option<HashMap<Title, u128>> {
    let mut lines = unseal(text)?.lines();
    if number(lines.next()?)? != key {
        return None;
    }

    let tests = lines.map(|line| {
        let (inputs, rest) = line.split_once(' ')?;
        let (namespace, name) = rest.split_once(' ')?;
        Some(((namespace.to_owned(), name.to_owned()), number(inputs)?))
    });
    tests.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back() {
        let tests = HashMap::from_iter([
            ((String::new(), "adds two".to_owned()), 7),
            (("Math.Ints".to_owned(), " spaces  kept ".to_owned()), 0),
        ]);
        let text = record(&tests, 5);
        assert_eq!(parse(&text, 5), Some(tests));
        assert_eq!(parse(&text, 6), None, "made another way");
        assert_eq!(parse(&text[..text.len() - 9], 5), None, "cut short");
        assert_eq!(parse("", 5), None);
    }
}
