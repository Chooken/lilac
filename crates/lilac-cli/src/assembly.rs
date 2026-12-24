//! `assembly` functions in a build: their lines are assembled first, in
//! a child `lilac assemble-check`, so an assembler error is a diagnostic
//! at its string (`E096`) and never reaches codegen.

use std::io::{Read as _, Write as _};
use std::process::{Command, ExitCode, Stdio};

use lilac_driver::{Cpu, Session};

/// Assembles `module`'s `assembly` functions, if any; each line the
/// assembler rejects is reported through `session` (and rendered, since a
/// program that compiled has no other diagnostics yet).
pub(crate) fn check(module: &lilac_ir::LirModule, session: &mut Session) -> Result<(), ()> {
    if module.assembly.is_empty() {
        return Ok(());
    }
    let Err(problems) = assemble(module, session.config.target, session.config.cpu) else {
        return Ok(());
    };
    for problem in problems {
        session.diags.emit(problem);
    }
    eprint!("{}", session.render_diagnostics());
    Err(())
}

/// `lilac assemble-check <triple> <cpu>`: assembles standard input for the
/// target and processor, on its own. Exits 0 when it assembles; an assembler error is
/// printed by LLVM, which ends the process with 1 ([`check`]).
pub(crate) fn cmd_assemble_check(args: &[String]) -> ExitCode {
    let Some(target) = args
        .first()
        .and_then(|triple| lilac_driver::Target::parse(triple).ok())
    else {
        eprintln!("assemble-check needs a target triple");
        return ExitCode::from(2);
    };
    let cpu = args.get(1).and_then(|name| Cpu::parse(name));
    let mut text = String::new();
    if std::io::stdin().read_to_string(&mut text).is_err() {
        return ExitCode::from(2);
    }
    let backend = lilac_codegen_llvm::LlvmBackend::new(target, lilac_codegen::OptLevel::O0)
        .with_cpu(cpu.unwrap_or_default());
    match backend.assemble(&text) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(2)
        }
    }
}

/// Assembles `module`'s `assembly` functions in a child `lilac`
/// (`assemble-check`), since an assembler error ends the process LLVM
/// reports it in ([`lilac_codegen_llvm::LlvmBackend::assemble`]). Each
/// error is an `E096` at the line's string.
fn assemble(
    module: &lilac_ir::LirModule,
    target: lilac_driver::Target,
    cpu: Cpu,
) -> Result<(), Vec<lilac_error::Diagnostic>> {
    let backend = lilac_codegen_llvm::LlvmBackend::new(target, lilac_codegen::OptLevel::O0);
    let (text, lines) = backend.assembly_text(module);
    let failure = |message: String| {
        vec![lilac_error::Diagnostic::error(
            lilac_error::codes::E096,
            format!("the assembly could not be checked: {message}"),
        )]
    };
    let exe = std::env::current_exe().map_err(|err| failure(err.to_string()))?;
    let mut child = Command::new(exe)
        .arg("assemble-check")
        .arg(target.to_triple())
        .arg(cpu.name())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| failure(err.to_string()))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(text.as_bytes())
            .map_err(|err| failure(err.to_string()))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|err| failure(err.to_string()))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let problems: Vec<lilac_error::Diagnostic> = stderr
        .lines()
        .filter_map(|line| assembler_error(line, &lines))
        .collect();
    if problems.is_empty() {
        return Err(failure(stderr.trim().to_owned()));
    }
    Err(problems)
}

/// The diagnostic for one line of LLVM's assembler output, `error: <inline
/// asm>:LINE:COLUMN: message`, at the string `lines` says LINE came from.
fn assembler_error(
    line: &str,
    lines: &[Option<lilac_span::Span>],
) -> Option<lilac_error::Diagnostic> {
    let rest = line.strip_prefix("error: <inline asm>:")?;
    let mut parts = rest.splitn(3, ':');
    let number: usize = parts.next()?.parse().ok()?;
    let column: usize = parts.next()?.parse().ok()?;
    let message = parts.next()?.trim();
    let diagnostic = lilac_error::Diagnostic::error(
        lilac_error::codes::E096,
        format!("the assembler rejects this line: {message}"),
    );
    Some(match lines.get(number.checked_sub(1)?).copied().flatten() {
        Some(span) => diagnostic.label(span, true, format!("at column {column} of the line")),
        None => diagnostic.note("in the directives the compiler writes around the lines"),
    })
}
