//! Runs a program in `lilac-interpret` in place of building it, so that a test can compare the two.

use std::path::{Path, PathBuf};

use lilac_driver::{Session, Target, COMPILE_STACK_BYTES};
use lilac_interpret::{Answer, End, Host, Interpreter, Limits};
use lilac_ir::{Entry, LirModule};

#[path = "../../src/std_fs.rs"]
#[allow(dead_code)]
mod std_fs;

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The functions that aren't run: those that `libraries/Lilac` names.
pub fn host() -> Host {
    let file = repository().join("libraries/Lilac/answers.json");
    let text = std::fs::read_to_string(file).expect("reads");
    let mut host = Host::default();
    for line in text.lines() {
        let words: Vec<&str> = line.split('"').collect();
        if let [_, name, _, answer, _] = words[..] {
            if let Some(answer) = Answer::named(answer) {
                host.answers.insert(name.to_owned(), answer);
            }
        }
    }
    assert!(host.answers.len() > 5, "{text}");
    host
}

/// The LIR of the program in the folder `root`, for `system`. `testing` as `lilac test` makes it.
pub fn compile(root: &Path, system: Target, testing: bool) -> (LirModule, Session) {
    let mut session = Session::new();
    session.config.target = system;
    session.config.entry = Entry::Native;
    session.config.require_entry = true;
    session.config.testing = testing;
    session.config.libraries = vec![
        ("Standard".to_owned(), repository().join("lib/Standard")),
        (
            "Transcript".to_owned(),
            repository().join("tests/libs/Transcript"),
        ),
    ];
    let root = root.to_owned();
    // The checker needs more of a stack than a test has.
    let compile = std::thread::Builder::new().stack_size(COMPILE_STACK_BYTES);
    let compiled = compile.spawn(move || {
        let module = session.compile_project(&root, &mut std_fs::StdFs);
        (module, session)
    });
    let (module, session) = compiled.expect("a thread").join().expect("no panic");
    let Ok(module) = module else {
        panic!("{}", session.render_diagnostics());
    };
    (module, session)
}

/// What the program in the folder `root` prints, up to its end.
#[allow(dead_code)]
pub fn output(root: &Path) -> String {
    let (module, _) = compile(root, Target::host(), false);
    let host = host();
    let limits = Limits {
        steps: u64::MAX,
        written: usize::MAX,
        ..Limits::default()
    };
    let mut interpreter = Interpreter::new(&module, &host, limits);
    let outcome = interpreter.run(".lilac.start");
    assert_eq!(outcome.end, End::Exited(0), "{:?}", outcome.calls);
    String::from_utf8(std::mem::take(&mut interpreter.written)).expect("a text")
}
