//! `lilac/try`: what a function does with some values, without a build (`docs/code-api-plan.md`,
//! "Trying a function").
//!
//! The function's file gets one more function, which makes the inputs from the code that somebody wrote
//! for them and calls it. That is compiled to LIR with the file's notes on (`build.notes`),
//! and runs in `lilac-interpret`. The one who asks brings the `@note`s that say what a value is, and what is to become of the
//! functions that would leave the program, so nothing here knows a library.

mod call;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender};
use lilac_driver::{Session, Target};
use lilac_interpret::{Answer, End, Host, Interpreter, Limits, Note};
use lilac_ir::{Entry, LirModule};
use lilac_manifest::{Settings, Spanned};
use lilac_module::{Fs, ParsedFiles};
use lilac_span::hash::HashMap;
use lilac_span::{SourceFile, Span};
use lsp_server::RequestId;
use lsp_types::Position;
use serde_json::{json, Value};

use crate::compile::{guarded, parse};
use crate::convert::LineIndex;
use crate::fs::OverlayFs;

use call::{function_at, Call};

/// The library that the reporter is mounted as.
const REPORTER: &str = "LilacTrying";

/// One question, with all it needs.
pub struct TryJob {
    /// The texts of the open files.
    pub overlay: HashMap<PathBuf, String>,
    /// The project's root.
    pub root: PathBuf,
    /// Its settings.
    pub settings: Settings,
    /// The system it is compiled for, whatever the project is made for: this computer's, but in tests.
    pub target: Target,
    /// Set when nobody wants the answer any more.
    pub cancel: Arc<AtomicBool>,
    /// What was asked for.
    pub wanted: Wanted,
}

/// What `lilac/try` is given.
#[derive(Clone, Debug, Default)]
pub struct Wanted {
    /// The function's file.
    pub path: PathBuf,
    /// Where its name is, in that file.
    pub position: Position,
    /// Lilac code for each input, that of the object a method belongs to first.
    pub inputs: Vec<String>,
    /// Lilac code with the two `@note`s.
    pub reporter: String,
    /// What becomes of functions that aren't run, by symbol ([`Answer::named`]).
    pub answers: Vec<(String, String)>,
    /// Functions that may go wrong ([`Host::guarded`]).
    pub guarded: Vec<String>,
}

impl Wanted {
    /// Reads the request's parameters, all but the file.
    #[must_use]
    pub fn from_json(path: PathBuf, params: &Value) -> Option<Self> {
        let texts = |name: &str| -> Vec<String> {
            let items = params.get(name).and_then(Value::as_array);
            let texts = items.into_iter().flatten().filter_map(Value::as_str);
            texts.map(str::to_owned).collect()
        };
        let answers = params.get("answers").and_then(Value::as_object);
        let answers = answers
            .into_iter()
            .flatten()
            .filter_map(|(name, answer)| Some((name.clone(), answer.as_str()?.to_owned())));
        Some(Self {
            path,
            position: serde_json::from_value(params.get("position")?.clone()).ok()?,
            inputs: texts("inputs"),
            reporter: params.get("reporter")?.as_str()?.to_owned(),
            answers: answers.collect(),
            guarded: texts("guarded"),
        })
    }
}

/// What answers a question that takes a compile of its own, with what the files parsed to for the
/// one before: the answer, or why there is none. It gives nothing when it was cancelled.
pub type Work = Box<dyn FnOnce(&mut ParsedFiles) -> Option<Result<Value, String>> + Send>;

/// What came of one, or the message of a panic.
pub type TryResult = Result<Option<Result<Value, String>>, String>;

struct Question {
    id: RequestId,
    cancel: Arc<AtomicBool>,
    work: Work,
}

/// The thread that tries functions and changes, one after the other, beside the one that checks.
pub struct TryWorker {
    jobs: Sender<Question>,
    /// The answers. There is none for what was cancelled, and the message of a panic for
    /// what the compiler failed at.
    pub results: Receiver<(RequestId, TryResult)>,
    /// What isn't answered yet.
    waiting: HashMap<RequestId, Arc<AtomicBool>>,
    thread: JoinHandle<()>,
}

impl TryWorker {
    /// Starts the thread, whose compiles share the trees `parsed` with others. `None` when the system has none left.
    #[must_use]
    pub fn start(parsed: &ParsedFiles) -> Option<Self> {
        let mut parsed = parsed.clone();
        let (jobs, job_receiver) = crossbeam_channel::unbounded::<Question>();
        let (result_sender, results) = crossbeam_channel::unbounded();
        let thread = std::thread::Builder::new()
            .name("lilac-try".to_owned())
            .stack_size(lilac_driver::COMPILE_STACK_BYTES)
            .spawn(move || {
                for Question { id, cancel, work } in job_receiver {
                    let is_wanted = !cancel.load(Ordering::Relaxed);
                    let result = guarded(|| if is_wanted { work(&mut parsed) } else { None });
                    if result_sender.send((id, result)).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            jobs,
            results,
            waiting: HashMap::default(),
            thread,
        })
    }

    /// Has `work`, which stops once `cancel` is set, answered some time later.
    pub fn ask(&mut self, id: RequestId, cancel: Arc<AtomicBool>, work: Work) {
        self.waiting.insert(id.clone(), Arc::clone(&cancel));
        // It fails when the thread is gone, which only `stop` ends.
        let _ = self.jobs.send(Question { id, cancel, work });
    }

    /// Nobody wants the answer to `id` any more.
    pub fn cancel(&self, id: &RequestId) {
        if let Some(cancel) = self.waiting.get(id) {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Notes that `id` has its answer.
    pub fn end(&mut self, id: &RequestId) {
        self.waiting.remove(id);
    }

    /// Ends the thread, and what it is at.
    pub fn stop(self) {
        for cancel in self.waiting.values() {
            cancel.store(true, Ordering::Relaxed);
        }
        drop(self.jobs);
        // Its panics were results.
        let _ = self.thread.join();
    }
}

/// Why nothing ran: `input` counts from 0, for a mistake in what was written for one.
fn problem(message: impl Into<String>, input: Option<usize>) -> Value {
    json!({ "problem": { "message": message.into(), "input": input } })
}

/// The files as somebody edits them, and the reporter in a folder that isn't there.
struct TryFs<'a> {
    files: OverlayFs<'a>,
    folder: &'a Path,
    reporter: &'a str,
    parsed: &'a mut ParsedFiles,
}

impl TryFs<'_> {
    fn file(&self) -> PathBuf {
        self.folder.join("reporter.lilac")
    }
}

impl Fs for TryFs<'_> {
    fn read(&mut self, path: &Path) -> std::io::Result<String> {
        if path == self.file() {
            return Ok(self.reporter.to_owned());
        }
        self.files.read(path)
    }

    fn read_bytes(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.files.read_bytes(path)
    }

    fn list_dir(&mut self, dir: &Path) -> std::io::Result<Vec<PathBuf>> {
        if dir == self.folder {
            return Ok(vec![self.file()]);
        }
        self.files.list_dir(dir)
    }

    fn canonicalize(&mut self, path: &Path) -> std::io::Result<PathBuf> {
        if path.starts_with(self.folder) {
            return Ok(path.to_owned());
        }
        self.files.canonicalize(path)
    }

    fn parsed(&mut self) -> Option<&mut ParsedFiles> {
        Some(self.parsed)
    }
}

impl TryJob {
    /// The answer to `lilac/try`. `None` when it was cancelled. `parsed` is what the files
    /// parsed to for the question before.
    #[must_use]
    pub fn run(mut self, parsed: &mut ParsedFiles) -> Option<Value> {
        let read = OverlayFs {
            overlay: &self.overlay,
        }
        .read(&self.wanted.path);
        let Ok(source) = read else {
            return Some(problem("the file can't be read", None));
        };
        let program = parse(&source);
        let offset = LineIndex::new(&source).offset(self.wanted.position);
        let found = offset.and_then(|offset| function_at(&program.items, None, offset));
        let Some(found) = found else {
            return Some(problem("there is no function here", None));
        };
        let call = match Call::write(&source, &found, &self.wanted.inputs) {
            Ok(call) => call,
            Err(message) => return Some(problem(message, None)),
        };

        let whole = source.clone() + &call.text;
        if let Ok(path) = std::fs::canonicalize(&self.wanted.path) {
            self.overlay.insert(path, whole.clone());
        }
        self.overlay.insert(self.wanted.path.clone(), whole);
        self.compile_and_run(source.len(), &call, parsed)
    }

    /// The file's name from the project's root on, as `build.notes` has it.
    fn name(&self) -> Option<String> {
        let whole = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        let path = whole(&self.wanted.path);
        let inside = path.strip_prefix(whole(&self.root)).ok()?;
        let parts: Vec<_> = inside.iter().map(|part| part.to_string_lossy()).collect();
        Some(parts.join("/"))
    }

    fn compile_and_run(
        &self,
        source_end: usize,
        call: &Call,
        parsed: &mut ParsedFiles,
    ) -> Option<Value> {
        let Some(name) = self.name() else {
            return Some(problem("the file isn't in the project", None));
        };
        let mut session = Session::new();
        session.configure(&self.settings);
        session.config.target = self.target;
        session.config.entry = Entry::Native;
        session.config.require_entry = true;
        session.config.check_unused = false;
        session.config.stack_traces = false;
        session.config.debug_info = false;
        session.config.library = false;
        session.config.cancel = Some(Arc::clone(&self.cancel));
        session.config.notes = vec![Spanned {
            value: name,
            span: Span::dummy(),
        }];
        session.config.tried = Some((call.name.clone(), REPORTER.to_owned()));
        let folder = self.root.join(".lilac-trying");
        let library = (REPORTER.to_owned(), folder.clone());
        session.config.libraries.push(library);

        let mut fs = TryFs {
            files: OverlayFs {
                overlay: &self.overlay,
            },
            folder: &folder,
            reporter: &self.wanted.reporter,
            parsed,
        };
        let compiled = session.compile_project(&self.root, &mut fs);
        if session.cancelled() {
            return None;
        }
        match compiled {
            Ok(module) => self.run_module(&module, &session, source_end, call),
            Err(_) => Some(Self::compile_problem(&session, source_end, call)),
        }
    }

    /// What is wrong with an input, or with the function or what it uses.
    fn compile_problem(session: &Session, source_end: usize, call: &Call) -> Value {
        let errors = session.diags.diagnostics();
        let place = |diagnostic: &lilac_error::Diagnostic| {
            let label = diagnostic.labels.iter().find(|label| label.primary)?;
            let is_added = session
                .source_map
                .file(label.span.file)
                .is_some_and(|file| file.src.ends_with(&call.text));
            let offset = (label.span.lo.0 as usize).checked_sub(source_end)?;
            is_added.then_some(offset)
        };
        let of_input = errors.iter().find_map(|error| {
            let offset = place(error)?;
            let is_in = |(start, end): &(usize, usize)| (*start..*end).contains(&offset);
            Some((error, call.inputs.iter().position(is_in)?))
        });
        if let Some((error, input)) = of_input {
            return problem(error.msg.to_string(), Some(input));
        }
        let Some(error) = errors.first() else {
            return problem("the project can't be compiled", None);
        };
        let place = error.labels.iter().find(|label| label.primary);
        let place = place.and_then(|label| session.source_map.location(label.span));
        problem(
            match place {
                Some(place) => format!("{place}: {}", error.msg),
                None => error.msg.to_string(),
            },
            None,
        )
    }

    fn run_module(
        &self,
        module: &LirModule,
        session: &Session,
        source_end: usize,
        call: &Call,
    ) -> Option<Value> {
        let files = session.project_files();
        let own = files.iter().find(|(file, _)| {
            let file = session.source_map.file(*file);
            file.is_some_and(|file| file.src.ends_with(&call.text))
        });
        let Some((own, file)) =
            own.and_then(|(own, _)| Some((*own, session.source_map.file(*own)?)))
        else {
            return Some(problem("the file isn't in the project", None));
        };
        let answers = self.wanted.answers.iter();
        let host = Host {
            answers: answers
                .filter_map(|(name, answer)| Some((name.clone(), Answer::named(answer)?)))
                .collect(),
            guarded: self.wanted.guarded.iter().cloned().collect(),
            own_files: std::iter::once(own).collect(),
            cancel: Some(Arc::clone(&self.cancel)),
            ..Host::default()
        };

        let (outcome, interpreter) =
            Interpreter::run_noted(module, &host, Limits::default(), ".lilac.start");
        let stopped = outcome.calls.iter().find(|(_, span)| {
            !span.is_dummy() && span.file == own && (span.lo.0 as usize) < source_end
        });
        let has_returned = !outcome
            .calls
            .iter()
            .any(|(name, _)| name.contains(&call.name));
        let index = LineIndex::of(file);
        let mut exit_code = 0;
        let (end, message) = match outcome.end {
            // The program ends after the function returned.
            End::Returned => ("returned", None),
            End::Exited(0) if has_returned => ("returned", None),
            End::Exited(code) => {
                exit_code = code;
                ("exited", None)
            }
            End::Panicked(message) => ("panicked", Some(message)),
            End::NotKnown(why) => ("notKnown", Some(why)),
            End::Cancelled => return None,
            End::TooLong => ("tooLong", None),
            End::TooMuchMemory => ("tooMuchMemory", None),
            End::TooDeep => ("tooDeep", None),
            End::BadAddress | End::Trapped => ("broken", None),
            End::CantRun(why) => ("cannotRun", Some(why)),
        };

        let note_of = |offset: usize| {
            let (line, column) = file.line_col(source_end + offset);
            interpreter.notes.get(&(line as u64, column as u64))
        };
        let text = |note: &Note| {
            let made = note.made.as_ref()?;
            Some(String::from_utf8_lossy(made).into_owned())
        };
        let gives: Vec<Value> = (call.gives.iter())
            .map(|given| {
                json!({
                    "name": given.name,
                    "type": given.type_name,
                    "isFailure": given.is_failure,
                    "made": note_of(given.offset).and_then(text),
                })
            })
            .collect();
        let mut places: Vec<_> = (interpreter.notes.iter())
            .filter_map(|((line, column), note)| Some((offset_of(file, *line, *column)?, note)))
            .filter(|(offset, _)| *offset < source_end)
            .collect();
        places.sort_by_key(|(offset, _)| *offset);
        let notes: Vec<Value> = (places.into_iter())
            .map(|(offset, note)| {
                json!({
                    "position": index.position(offset),
                    "rounds": note.rounds(),
                    "type": note.type_name,
                    "made": text(note),
                })
            })
            .collect();
        Some(json!({
            "end": end,
            "message": message,
            "code": exit_code,
            "hasFailed": call.failed.is_some_and(|offset| note_of(offset).is_some()),
            "stoppedAt": (end != "returned")
                .then_some(stopped)
                .flatten()
                .map(|(_, span)| index.position(span.lo.0 as usize)),
            "gives": gives,
            "notes": notes,
            "written": String::from_utf8_lossy(&interpreter.written),
        }))
    }
}

/// The place that [`SourceFile::line_col`] gives `line` and `column` for.
fn offset_of(file: &SourceFile, line: u64, column: u64) -> Option<usize> {
    let start = file.line_start(usize::try_from(line).ok()?);
    let before = usize::try_from(column).ok()?.checked_sub(1)?;
    let letters: usize = file.src[start..]
        .chars()
        .take(before)
        .map(char::len_utf8)
        .sum();
    Some(start + letters)
}
