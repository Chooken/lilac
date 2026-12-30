//! `lilac run`: build the program, then run it. A host program runs here,
//! with the arguments after `--`, and `lilac run` exits with its code. An
//! iOS app is installed and launched in the Simulator or on the device
//! (`crate::ios::install_and_launch`), its output shown here.

use std::process::{Command, ExitCode};

use crate::build;
use crate::ios;

pub fn cmd_run(args: &[String]) -> ExitCode {
    let (ours, program_args) = match args.iter().position(|arg| arg == "--") {
        Some(at) => (&args[..at], &args[at + 1..]),
        None => (args, &[][..]),
    };
    let built = match build::build(ours, build::Purpose::Use, None) {
        Ok(built) => built,
        Err(code) => return code,
    };
    if let Some(app) = &built.app {
        if !program_args.is_empty() {
            eprintln!("error: an iOS app takes no command-line arguments");
            return ExitCode::from(2);
        }
        let reporter = &built.reporter;
        let step = |verb: &str, what: &str| reporter.status(verb, what);
        return match ios::install_and_launch(built.target, &built.settings.ios, app, &step) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                reporter.error(&err);
                ExitCode::from(1)
            }
        };
    }
    if built.target != built.session.config.host {
        eprintln!(
            "error: `lilac run` runs programs for this machine; `{}` is built for `{}`",
            build::display_path(&built.exe),
            built.target
        );
        return ExitCode::from(2);
    }
    built
        .reporter
        .status("Running", &build::display_path(&built.exe));
    let started = Command::new(&built.exe).args(program_args).spawn();
    // What compiling took is freed while the program runs.
    drop((built.module, built.session));
    match started.and_then(|mut program| program.wait()) {
        Ok(status) => status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from),
        Err(err) => {
            built.reporter.error(&format!(
                "cannot run {}: {err}",
                build::display_path(&built.exe)
            ));
            ExitCode::from(1)
        }
    }
}
