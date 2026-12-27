//! `lilac report matches|unsafe|copies`: places in a program worth a look now and
//! then, none of them a mistake. It changes no build, and a program that
//! compiles always gives exit code 0.

use std::process::ExitCode;

use lilac_driver::{Finding, Keep, Report, Session};

/// The reports, by the word that asks for each.
const REPORTS: [(&str, Report); 3] = [
    ("matches", Report::Matches),
    ("unsafe", Report::Unsafe),
    ("copies", Report::Copies),
];

const USAGE: &str = "usage: lilac report <what> [<file-or-dir>]

  matches  each `match` with no `else` that leaves variants out
  unsafe   each place whose safety rests on who wrote it
  copies   each copy that runs an `@on_copy`, and each move nobody wrote

It lists what is in the project. `--verbose` adds the libraries.";

pub fn cmd_report(args: &[String]) -> ExitCode {
    let word = args.iter().position(|arg| !arg.starts_with('-'));
    let Some(word) = word else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let mut rest = args.to_vec();
    let word = rest.remove(word);
    let Some((_, report)) = REPORTS.iter().find(|(name, _)| *name == word) else {
        let hint = crate::did_you_mean(&word, &REPORTS.map(|(name, _)| name));
        eprintln!("there is no report `{word}`{hint}\n\n{USAGE}");
        return ExitCode::from(2);
    };

    let mut common = match crate::parse_common(&rest, false) {
        Ok(common) => common,
        Err(code) => return code,
    };
    let quiet = common.quiet();
    let input = match common.configure() {
        Ok((_, input)) => input,
        Err(code) => return code,
    };
    let mut session = common.session;
    session.config.keep_analysis = Keep::Analysis;
    let result = match crate::compile_input(&mut session, &input, &mut crate::StdFs, None) {
        Ok((result, _)) => result,
        Err(code) => return code,
    };
    crate::print_diagnostics(&session, quiet);
    if result.is_err() {
        return ExitCode::from(1);
    }

    print_findings(&session, *report);
    ExitCode::SUCCESS
}

/// One line for each finding, then how many there are and what they leave out.
fn print_findings(session: &Session, report: Report) {
    let is_verbose = session.config.opts.verbose;
    let found = session.findings(report);
    let (shown, left_out): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|finding| finding.is_own || is_verbose);

    for finding in &shown {
        println!("{}", line(session, finding));
    }
    if !shown.is_empty() {
        println!();
    }

    let more = match left_out.len() {
        0 => String::new(),
        count => format!(" ({count} more in libraries: `--verbose` lists them)"),
    };
    let places = if shown.len() == 1 { "place" } else { "places" };
    println!("{} {places}{more}", shown.len());
    println!("{}", limits(report));
}

fn line(session: &Session, finding: &Finding) -> String {
    let at = session.source_map.location(finding.span);
    let at = at.unwrap_or_default();
    let function = finding.function.as_ref();
    let function = function.map_or(String::new(), |name| format!(" (in `{name}`)"));
    format!("{at}: {}{function}", finding.text)
}

/// What a report does not say.
fn limits(report: Report) -> &'static str {
    match report {
        Report::Matches => "`else {}` says that leaving the others out is meant.",
        Report::Unsafe => {
            "Not covered: what a library does with what it is given (such as a function whose \
             docs say what the caller must keep to), what C does, and whether any of these is \
             right. An empty list proves nothing."
        }
        Report::Copies => {
            "Copies that run no hook, such as a number's, are not listed. A hook may allocate, \
             and may not. In a generic function the types are those it is used with."
        }
    }
}
