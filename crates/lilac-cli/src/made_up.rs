//! Running one test, and what `lilac test` does for one that tries made-up
//! inputs (`Standard.Testing.for_any`, `docs/made-up-inputs-plan.md`).
//!
//! Such a test writes `INPUT_MARK` and an input to standard error before it
//! tries it, so the input is known however the test ends. After a panic the
//! test is started again to look for a smaller input that fails in the same
//! place: it writes `SMALLER_MARK` and each better one. Then it runs a last
//! time with the best, which it shows, and that is what is reported. The
//! test reads what it is to do in `LILAC_TEST_INPUTS`.
//!
//! What an input is, this file doesn't know: it hands back what it was given.

use std::fmt::Write as _;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use crate::looks::LOOK_MARK;

/// The variable that names the test to run (`Standard.Testing.run`).
pub const TEST_VAR: &str = "LILAC_TEST";

/// The variable that says which made-up inputs to try, in words such as
/// `seed=7` and `show=0:12`.
pub const INPUTS_VAR: &str = "LILAC_TEST_INPUTS";

/// What comes before an input that is tried next, or before nothing when a
/// `for_any` is through. A NUL ends it.
const INPUT_MARK: &str = "lilac-test tries input\0";

/// The same for a smaller input that fails too.
const SMALLER_MARK: &str = "lilac-test smaller input\0";

/// All that is no part of what a test writes.
const MARKS: [&str; 3] = [INPUT_MARK, SMALLER_MARK, LOOK_MARK];

/// How long one made-up input may take.
const LIMIT: Duration = Duration::from_secs(20);

/// The same for one that is known to take forever, and is only shown.
const SHORT_LIMIT: Duration = Duration::from_secs(2);

/// What `--seed=` and `--inputs=` ask for.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Inputs {
    pub seed: Option<i64>,
    pub count: Option<u32>,
    /// What else was given, such as `--release`, which running it again needs
    /// too.
    pub others: Vec<String>,
}

impl Inputs {
    /// Whether anything but the usual inputs is asked for.
    pub fn are_asked(&self) -> bool {
        self.seed.is_some() || self.count.is_some()
    }

    /// As words for `LILAC_TEST_INPUTS`.
    fn words(&self) -> String {
        let mut words = String::new();
        if let Some(seed) = self.seed {
            let _ = write!(words, "seed={seed} ");
        }
        if let Some(count) = self.count {
            let _ = write!(words, "count={count} ");
        }
        words
    }

    /// The command that runs the test called `name` with these again.
    fn command(&self, name: &str) -> String {
        let mut command = "lilac test".to_owned();
        for other in &self.others {
            let _ = write!(command, " {other}");
        }
        let _ = write!(command, " --filter=\"{name}\"");
        if let Some(seed) = self.seed {
            let _ = write!(command, " --seed={seed}");
        }
        if let Some(count) = self.count {
            let _ = write!(command, " --inputs={count}");
        }
        command
    }
}

/// How a test ended.
pub struct Ended {
    pub stdout: String,
    /// Without the marks of this file.
    pub stderr: String,
    pub code: Option<i32>,
    /// The exit code, or what ended it.
    pub how: String,
    /// The made-up input that was being tried.
    input: Option<String>,
    /// The last smaller input that was found.
    smaller: Option<String>,
    /// What it said it looked at, in order.
    looks: Vec<Vec<u8>>,
    /// Whether it was stopped, since one input took too long.
    is_stopped: bool,
}

/// Runs the test `index` of `exe`, called `name`: what it said it looked at, `None` when
/// that can't be read, or why it failed, by `judge`.
pub fn run(
    exe: &Path,
    index: usize,
    name: &str,
    inputs: &Inputs,
    judge: impl Fn(&Ended) -> Result<(), String>,
) -> Result<Option<Vec<Vec<u8>>>, String> {
    let words = inputs.words();
    let first = start(exe, index, &words, LIMIT)?;
    let Err(report) = judge(&first) else {
        let is_whole = !super::test::holds_torn_mark(&first.stderr);
        return Ok(is_whole.then_some(first.looks));
    };
    let Some(input) = first.input else {
        return Err(report);
    };

    // Only a panic can be kept in its thread while others are tried.
    let mut best = input;
    if first.code == Some(super::test::PANIC_CODE) {
        let search = start(exe, index, &format!("{words}search={best}"), LIMIT)?;
        best = search.smaller.unwrap_or(best);
    }

    let limit = if first.is_stopped { SHORT_LIMIT } else { LIMIT };
    let last = start(exe, index, &format!("{words}show={best}"), limit)?;
    let seed = inputs.seed.unwrap_or(1);
    let again = inputs.command(name);
    let mut report = match judge(&last) {
        Err(report) => report,
        Ok(()) => format!(
            "{report}It didn't fail when it got the same made-up input again, so it isn't the \
             same each time.\n"
        ),
    };
    if first.is_stopped {
        let _ = writeln!(
            report,
            "It was stopped after {} seconds with this one input.",
            LIMIT.as_secs()
        );
    }
    let _ = writeln!(
        report,
        "The input is from seed {seed}. To run it again: {again}"
    );
    Err(report)
}

/// Runs the test `index` of `exe` once. `words` say which made-up inputs, if
/// it asks for any, and one of them may take as long as `limit`.
fn start(exe: &Path, index: usize, words: &str, limit: Duration) -> Result<Ended, String> {
    let failed = |err: std::io::Error| format!("could not run the test: {err}\n");
    let mut command = Command::new(exe);
    command
        .env(TEST_VAR, index.to_string())
        .env_remove(INPUTS_VAR)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !words.is_empty() {
        command.env(INPUTS_VAR, words);
    }
    let mut child = command.spawn().map_err(failed)?;
    let mut stdout = child.stdout.take().expect("a pipe was asked for");
    let mut stderr = child.stderr.take().expect("a pipe was asked for");
    let (send, receive) = mpsc::channel();

    let (stdout, marks) = std::thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let mut bytes = Vec::new();
            // What came before an error is all there is to show.
            let _ = stdout.read_to_end(&mut bytes);
            bytes
        });
        scope.spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(count @ 1..) = stderr.read(&mut chunk) {
                if send.send(chunk[..count].to_vec()).is_err() {
                    break;
                }
            }
        });
        let marks = watch(&mut child, &receive, words.contains('='), limit);
        (reader.join().unwrap_or_default(), marks)
    });
    let status = child.wait().map_err(failed)?;

    Ok(Ended {
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&marks.text).into_owned(),
        code: status.code(),
        how: match status.code() {
            _ if marks.is_stopped => "stopped".to_owned(),
            Some(code) => format!("exit code {code}"),
            None => status.to_string(),
        },
        input: marks.input,
        smaller: marks.smaller,
        looks: marks.looks,
        is_stopped: marks.is_stopped,
    })
}

/// What a test wrote to standard error.
#[derive(Debug, Default)]
struct Marks {
    /// What is no mark.
    text: Vec<u8>,
    input: Option<String>,
    smaller: Option<String>,
    looks: Vec<Vec<u8>>,
    is_stopped: bool,
    /// What came last and may be the start of a mark.
    rest: Vec<u8>,
}

impl Marks {
    /// Takes what came next.
    fn take(&mut self, bytes: &[u8]) {
        self.rest.extend_from_slice(bytes);
        loop {
            let first = MARKS
                .iter()
                .filter_map(|mark| find(&self.rest, mark.as_bytes()).map(|at| (at, *mark)))
                .min();
            let Some((at, mark)) = first else {
                break;
            };
            let from = at + mark.len();
            let Some(end) = self.rest[from..].iter().position(|&byte| byte == 0) else {
                // The rest of it is still to come.
                return;
            };
            let said = self.rest[from..from + end].to_vec();
            if mark == LOOK_MARK {
                self.looks.push(said);
            } else {
                let input = String::from_utf8_lossy(&said).into_owned();
                let input = Some(input).filter(|input| !input.is_empty());
                if mark == SMALLER_MARK {
                    self.smaller = input;
                } else {
                    self.input = input;
                }
            }
            self.text.extend_from_slice(&self.rest[..at]);
            self.rest.drain(..=from + end);
        }

        // All but what a mark could begin with.
        let longest = SMALLER_MARK.len().min(self.rest.len());
        let kept = (1..=longest)
            .rev()
            .find(|&length| {
                let end = &self.rest[self.rest.len() - length..];
                MARKS.iter().any(|mark| mark.as_bytes().starts_with(end))
            })
            .unwrap_or(0);
        let whole = self.rest.len() - kept;
        self.text.extend(self.rest.drain(..whole));
    }
}

fn find(text: &[u8], part: &[u8]) -> Option<usize> {
    text.windows(part.len()).position(|window| window == part)
}

/// Reads what `child` writes to standard error to its end. While a made-up
/// input is tried, or from the start when `is_timed`, silence for as long as
/// `limit` stops it.
fn watch(
    child: &mut Child,
    receive: &mpsc::Receiver<Vec<u8>>,
    is_timed: bool,
    limit: Duration,
) -> Marks {
    let mut marks = Marks::default();
    loop {
        let bytes = if (is_timed || marks.input.is_some()) && !marks.is_stopped {
            match receive.recv_timeout(limit) {
                Ok(bytes) => bytes,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    marks.is_stopped = true;
                    // It may have ended just now.
                    let _ = child.kill();
                    continue;
                }
            }
        } else {
            match receive.recv() {
                Ok(bytes) => bytes,
                Err(_) => break,
            }
        };
        marks.take(&bytes);
    }
    let rest = std::mem::take(&mut marks.rest);
    marks.text.extend(rest);
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_taken_out_wherever_the_text_is_cut() {
        let text = "a\n\
                    lilac-test tries input\u{0}0:1\0\
                    lilac-test tries input\u{0}0:2\0b lilac-\
                    lilac-test smaller input\u{0}0:=1,\0c";
        for size in 1..text.len() {
            let mut marks = Marks::default();
            for chunk in text.as_bytes().chunks(size) {
                marks.take(chunk);
            }
            marks.text.extend(std::mem::take(&mut marks.rest));
            assert_eq!(String::from_utf8_lossy(&marks.text), "a\nb lilac-c");
            assert_eq!(marks.input.as_deref(), Some("0:2"));
            assert_eq!(marks.smaller.as_deref(), Some("0:=1,"));
        }
    }

    #[test]
    fn no_input_is_tried_after_the_last_one() {
        let mut marks = Marks::default();
        marks.take(b"lilac-test tries input\x000:1\0lilac-test tries input\0\0after");
        assert_eq!(marks.input, None);
        assert_eq!(marks.text, b"after");
    }

    #[test]
    fn a_failure_says_how_to_run_it_again() {
        let usual = Inputs::default();
        assert_eq!(usual.words(), "");
        assert_eq!(usual.command("a b"), "lilac test --filter=\"a b\"");
        let asked = Inputs {
            seed: Some(-7),
            count: Some(500),
            others: vec!["--release".to_owned(), "game".to_owned()],
        };
        assert_eq!(asked.words(), "seed=-7 count=500 ");
        assert_eq!(
            asked.command("a b"),
            "lilac test --release game --filter=\"a b\" --seed=-7 --inputs=500"
        );
    }
}
