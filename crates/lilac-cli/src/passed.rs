//! Which tests passed, and what each one's answer depended on
//! (`docs/roadmap-done.md` 23.1 and 23.4): one whose number is as it was, and for which all it
//! looked at is as it was, passes again, so `lilac test` need not run it. The record is
//! `<name>.passed`, beside the object files.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use lilac_driver::{Cpu, TestInfo, TestInputs};
use lilac_manifest::Settings;
use lilac_span::hash::{Fingerprint, HashMap};

use crate::build::{write_file, Built};
use crate::kept::{compiler, number, seal, unseal};
use crate::linked::linked;
use crate::looks::{self, Found, Look, Looked, Settled};

/// A test's namespace and name.
type Title = (String, String);

/// How a test passed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Pass {
    /// The number of all it reaches in the program.
    inputs: u128,
    /// What it looked at, and what was there before it began. `None` when nobody
    /// knew that: then it has to run once more.
    looks: Vec<(Look, Option<u128>)>,
}

/// The tests that passed, by how the program was made.
pub struct Passed {
    path: PathBuf,
    /// Everything that made the program but its code.
    key: u128,
    tests: HashMap<Title, Pass>,
    /// What was there before the tests of this run.
    before: Found,
    settled: Settled,
}

impl Passed {
    /// Reads the record beside `object`, and looks at what `tests` looked at the last
    /// time. A record of a program made another way knows of none.
    pub fn read<'t>(
        object: &Path,
        key: u128,
        tests: impl IntoIterator<Item = &'t TestInfo>,
    ) -> Self {
        let path = object.with_extension("passed");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let known = parse(&text, key).unwrap_or_default();
        let looks = tests.into_iter().filter_map(|test| known.get(&title(test)));
        let looks = looks.flat_map(|pass| pass.looks.iter().map(|(look, _)| look));
        let before = looks::find(looks);
        Self {
            path,
            key,
            tests: known,
            before,
            settled: Settled::begin(),
        }
    }

    /// Whether `test` passed when all it reaches and looks at was as it is now.
    pub fn has(&self, test: &TestInfo) -> bool {
        let pass = self.tests.get(&title(test));
        pass.is_some_and(|pass| {
            inputs(test) == Some(pass.inputs) && self.first_change(pass).is_none()
        })
    }

    /// What keeps `test` from being skipped, though its code is as it was.
    pub fn change(&self, test: &TestInfo) -> Option<String> {
        let pass = self.tests.get(&title(test))?;
        if inputs(test) != Some(pass.inputs) {
            return None;
        }
        self.first_change(pass).map(Look::subject)
    }

    fn first_change<'p>(&self, pass: &'p Pass) -> Option<&'p Look> {
        let changed = pass.looks.iter().find(|(look, was)| {
            let is = self.before.get(look).copied().flatten();
            was.is_none() || is != *was
        });
        changed.map(|(look, _)| look)
    }

    /// Notes how the tests of this run ended: what each that passed looked at, `None` for one
    /// that failed or whose looks can't be told.
    pub fn note(&mut self, mut ended: Vec<(&TestInfo, Option<Looked>)>) {
        for (test, looked) in &mut ended {
            if let Some(looked) = looked {
                looked.extend(
                    variables(test)
                        .iter()
                        .map(|name| (Look::at_variable(name), false)),
                );
            }
        }

        let looked = ended.iter().filter_map(|(_, looked)| looked.as_ref());
        let after = looks::find(looked.flatten().map(|(look, _)| look));
        for (test, looked) in &ended {
            let pass = inputs(test)
                .zip(looked.as_ref())
                .map(|(inputs, looked)| Pass {
                    inputs,
                    looks: looked
                        .iter()
                        .map(|(look, is_changed)| {
                            (look.clone(), self.was(look, *is_changed, &after))
                        })
                        .collect(),
                });
            match pass {
                Some(pass) => self.tests.insert(title(test), pass),
                None => self.tests.remove(&title(test)),
            };
        }
    }

    /// What `look` found when the test began, where that is known. `is_changed` says that the test
    /// may have changed it since.
    fn was(&mut self, look: &Look, is_changed: bool, after: &Found) -> Option<u128> {
        let after = after.get(look).copied().flatten();
        match self.before.get(look) {
            Some(before) if is_changed => *before,
            // Somebody else changed it while the tests ran.
            Some(before) => before.filter(|_| *before == after),
            None => after.filter(|_| !is_changed && self.settled.is(look)),
        }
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
        Some(TestInputs::Program { number, .. }) => Some(number),
        _ => None,
    }
}

/// The environment variables that manifests say `test` goes by.
fn variables(test: &TestInfo) -> &[String] {
    match &test.inputs {
        Some(TestInputs::Program { variables, .. }) => variables,
        _ => &[],
    }
}

/// Everything that made `built` but its code: the compiler, the settings, what
/// is in the files the linker was given, and the processor, by which C libraries choose their way.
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
        "{:?} {:?} {:?} {:?} {:?} {} {} {} {} {}",
        Cpu::Native.features(config.host.arch),
        config.target,
        config.cpu.features(config.target.arch),
        config.optimize,
        config.entry,
        config.checks_overflow(),
        config.checks_nan(),
        config.frame_pointers,
        config.stack_traces,
        config.debug_info,
    ));

    let dir = settings.manifest_dir.as_deref().unwrap_or(Path::new("."));
    if let Some(script) = &settings.link_script {
        whole.add(&std::fs::read(script).unwrap_or_default());
    }
    for (name, contents) in linked(
        &settings.link_args,
        built.session.imports(),
        dir,
        &built.exe,
    ) {
        whole.add(name.as_bytes());
        whole.add(&contents.to_le_bytes());
    }
    whole.finish()
}

/// A line for each thing that was looked at: what was there, and the look. Then one for each
/// test: its number, how many of those it looked at and which, its namespace and its name.
fn record(tests: &HashMap<Title, Pass>, key: u128) -> String {
    let mut tests: Vec<(&Title, &Pass)> = tests.iter().collect();
    tests.sort_by_key(|(title, _)| *title);
    let mut numbers: HashMap<&(Look, Option<u128>), usize> = HashMap::default();
    let (mut looks, mut lines) = (String::new(), String::new());
    for ((namespace, name), pass) in tests {
        let _ = write!(lines, "{:x} {}", pass.inputs, pass.looks.len());
        for look in &pass.looks {
            let next = numbers.len();
            let number = *numbers.entry(look).or_insert_with(|| {
                let was = look
                    .1
                    .map_or_else(|| "?".to_owned(), |was| format!("{was:x}"));
                let _ = writeln!(looks, "{was} {}", look.0.text());
                next
            });
            let _ = write!(lines, " {number}");
        }
        let _ = writeln!(lines, " {namespace} {name}");
    }
    seal(&format!("{key:x}\n{}\n{looks}{lines}", numbers.len()))
}

/// What the record `text` says, when it is whole and of a program made as `key`
/// says.
fn parse(text: &str, key: u128) -> Option<HashMap<Title, Pass>> {
    let mut lines = unseal(text)?.split_terminator('\n');
    if number(lines.next()?)? != key {
        return None;
    }

    let count: usize = lines.next()?.parse().ok()?;
    let mut looks = Vec::new();
    for _ in 0..count {
        let (was, look) = lines.next()?.split_once(' ')?;
        let was = match was {
            "?" => None,
            was => Some(number(was)?),
        };
        looks.push((Look::of_text(look)?, was));
    }

    let tests = lines.map(|line| {
        let mut rest = line;
        let mut next = || {
            let (word, after) = rest.split_once(' ')?;
            rest = after;
            Some(word)
        };
        let inputs = number(next()?)?;
        let count: usize = next()?.parse().ok()?;
        let mut own = Vec::new();
        for _ in 0..count {
            own.push(looks.get(next()?.parse::<usize>().ok()?)?.clone());
        }
        let title = (next()?.to_owned(), rest.to_owned());
        Some((title, Pass { inputs, looks: own }))
    });
    tests.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looks::How;

    #[test]
    fn a_record_reads_back() {
        let look = |path: &str, but: &[&str]| Look {
            how: How::Names,
            path: path.to_owned(),
            but: but.iter().map(|name| (*name).to_owned()).collect(),
        };
        let shared = (look("a folder/x", &[]), Some(9));
        let odd = (look("a\\t\tb\nc", &["one", "two words"]), None);
        let pass = |inputs, looks: &[&(Look, Option<u128>)]| Pass {
            inputs,
            looks: looks.iter().copied().cloned().collect(),
        };
        let tests = HashMap::from_iter([
            ((String::new(), "adds two".to_owned()), pass(7, &[&shared])),
            (
                ("Math.Ints".to_owned(), " spaces  kept ".to_owned()),
                pass(0, &[&odd, &shared]),
            ),
            ((String::new(), "3 words here".to_owned()), pass(1, &[])),
        ]);
        let text = record(&tests, 5);
        assert_eq!(parse(&text, 5), Some(tests));
        assert_eq!(parse(&text, 6), None, "made another way");
        assert_eq!(parse(&text[..text.len() - 9], 5), None, "cut short");
        assert_eq!(parse("", 5), None);
    }

    #[test]
    fn what_was_there_before_a_test_counts() {
        let look = Look {
            how: How::Contents,
            path: "a".to_owned(),
            but: Vec::new(),
        };
        let was = |before: Option<Option<u128>>, is_changed, after| {
            let mut passed = Passed {
                path: PathBuf::new(),
                key: 0,
                tests: HashMap::default(),
                before: before
                    .map(|before| (look.clone(), before))
                    .into_iter()
                    .collect(),
                settled: Settled::begin(),
            };
            let after = HashMap::from_iter([(look.clone(), after)]);
            passed.was(&look, is_changed, &after)
        };
        assert_eq!(was(Some(Some(1)), false, Some(1)), Some(1));
        assert_eq!(
            was(Some(Some(1)), false, Some(2)),
            None,
            "changed by others"
        );
        assert_eq!(was(Some(Some(1)), true, Some(2)), Some(1), "by itself");
        assert_eq!(was(Some(None), true, Some(2)), None, "it couldn't be told");
        assert_eq!(was(None, true, Some(2)), None, "nobody knew of it");
    }
}
