//! `lilac profile`: builds the program in Release, with the names that a
//! profile needs, so that it records itself ([`Purpose::Profile`]), and then
//! starts the tool that runs it and says where the time went. That one is
//! written in Lilac (`tools/profile`), since it reads profiles with the library
//! `Profile`. What is here only decides what to build.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use lilac_driver::Os;

use crate::build::{self, Purpose};
use crate::link;

/// The tool's name, beside `lld` in an install.
const TOOL: &str = "lilac-profile";

/// Where the tool's code is in a checkout.
const TOOL_PROJECT: &str = "tools/profile";

/// The folder of that checkout, for a `lilac` that wasn't built inside it.
const CHECKOUT_VAR: &str = "LILAC_CHECKOUT";

/// What was asked for.
#[derive(Debug, Default, PartialEq, Eq)]
struct Asked {
    /// `--compare`: with the program of the last profile, or `before`.
    compare: bool,
    before: Option<String>,
    /// `--live=`: a program that runs already, by its process's number or name.
    /// Nothing is built for it.
    watched: Option<String>,
    /// `--build-only`: says where the program is, and runs nothing.
    only_builds: bool,
    /// `--live`, `--runs=`, `--seconds=` and `--after=`, which the tool reads.
    for_tool: Vec<String>,
    /// The rest, for the build.
    for_build: Vec<String>,
}

fn parse_flags(args: &[String]) -> Result<Asked, String> {
    let mut asked = Asked::default();
    for arg in args {
        let number = ["--runs=", "--seconds=", "--after="]
            .iter()
            .find_map(|flag| arg.strip_prefix(flag).map(|value| (*flag, value)));
        if arg == "--compare" {
            asked.compare = true;
        } else if let Some(program) = arg.strip_prefix("--compare=") {
            if program.is_empty() {
                return Err("--compare= needs a program that `lilac profile` built".to_owned());
            }
            asked.compare = true;
            asked.before = Some(program.to_owned());
        } else if arg == "--build-only" {
            asked.only_builds = true;
        } else if arg == "--live" {
            asked.for_tool.push(arg.clone());
        } else if let Some(program) = arg.strip_prefix("--live=") {
            if program.is_empty() {
                return Err(
                    "--live= needs the number or the name of a program that runs".to_owned(),
                );
            }
            asked.watched = Some(program.to_owned());
        } else if let Some((flag, value)) = number {
            if !is_amount(flag, value) {
                return Err(format!("{flag} needs a number above 0"));
            }
            asked.for_tool.push(arg.clone());
        } else if arg == "-o" || arg.starts_with("--emit=") {
            return Err(format!(
                "`lilac profile` takes no `{arg}`: it runs what it builds"
            ));
        } else {
            asked.for_build.push(arg.clone());
        }
    }
    if asked.only_builds {
        let other = if asked.compare {
            Some("--compare")
        } else if asked.watched.is_some() {
            Some("--live=")
        } else {
            asked.for_tool.first().map(String::as_str)
        };
        if let Some(other) = other {
            return Err(format!(
                "`--build-only` runs nothing, so `{other}` doesn't go with it"
            ));
        }
    }
    let is_live = asked.for_tool.iter().any(|flag| flag == "--live");
    if asked.compare && (is_live || asked.watched.is_some()) {
        return Err("`--compare` runs programs many times, and shows none of them live".to_owned());
    }
    let builds = asked.for_build.iter().any(|arg| arg != "-q");
    let runs = asked
        .for_tool
        .iter()
        .any(|arg| !arg.starts_with("--seconds="));
    if asked.watched.is_some() && (builds || runs) {
        return Err(
            "`--live=` watches a program that runs already, so only `--seconds=` goes with it"
                .to_owned(),
        );
    }
    Ok(asked)
}

/// Runs are whole, and seconds may have a fraction.
fn is_amount(flag: &str, value: &str) -> bool {
    let is_number = value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.');
    is_number
        && value.parse::<f64>().is_ok_and(|amount| amount > 0.0)
        && (flag != "--runs=" || !value.contains('.'))
}

/// The build's flags, with Release and names unless they say something else.
fn build_flags(asked: &[String], host: Os) -> Vec<String> {
    let mut flags = vec!["--release".to_owned()];
    // Windows says without it who called whom.
    if host != Os::Windows {
        flags.push("--frame-pointers=on".to_owned());
    }
    flags.extend(asked.iter().cloned());
    flags.push("--debug-info=on".to_owned());
    flags
}

pub fn cmd_profile(args: &[String]) -> ExitCode {
    let (ours, program_args) = match args.iter().position(|arg| arg == "--") {
        Some(at) => (&args[..at], &args[at + 1..]),
        None => (args, &[][..]),
    };
    let asked = match parse_flags(ours) {
        Ok(asked) => asked,
        Err(problem) => {
            eprintln!("{problem}\n{}", crate::HELP_HINT);
            return ExitCode::from(2);
        }
    };
    if asked.only_builds && !program_args.is_empty() {
        eprintln!(
            "`--build-only` runs nothing, so arguments for the program don't go with it\n{}",
            crate::HELP_HINT
        );
        return ExitCode::from(2);
    }
    if let Some(program) = &asked.watched {
        return watch(program, &asked.for_tool);
    }
    let purpose = if asked.compare {
        Purpose::Compare
    } else {
        Purpose::Profile
    };

    let host = lilac_driver::Target::host().os;
    let built = match build::build(&build_flags(&asked.for_build, host), purpose, None) {
        Ok(built) => built,
        Err(code) => return code,
    };
    if built.target != built.session.config.host {
        eprintln!(
            "error: `lilac profile` runs programs for this machine; `{}` is built for `{}`",
            build::display_path(&built.exe),
            built.target
        );
        return ExitCode::from(2);
    }

    if asked.only_builds {
        let program = std::path::absolute(&built.exe).unwrap_or(built.exe);
        let said = writeln!(std::io::stdout(), "{}", program.display());
        return said.map_or(ExitCode::FAILURE, |()| ExitCode::SUCCESS);
    }

    let mut wanted = asked.for_tool;
    let folder = built.build_dir.join("profile");
    wanted.push(format!("--folder={}", folder.display()));
    wanted.push(format!("--program={}", built.exe.display()));
    wanted.push(format!("--source={}", code_folder(&built.input).display()));
    if asked.compare {
        let before = asked
            .before
            .map_or_else(|| last_profiled(&built.exe), PathBuf::from);
        if !before.is_file() {
            built.reporter.error(&format!(
                "there is no `{}` to compare with: run `lilac profile` first, then change the code",
                build::display_path(&before)
            ));
            return ExitCode::from(1);
        }
        wanted.push(format!("--before={}", before.display()));
    }
    wanted.push("--".to_owned());
    wanted.extend(program_args.iter().cloned());

    let tool = match find_tool() {
        Ok(tool) => tool,
        Err(problem) => {
            built.reporter.error(&problem);
            return ExitCode::from(1);
        }
    };
    let reporter = built.reporter;
    // What compiling took is freed while the program runs.
    drop((built.module, built.session));
    start(&tool, &wanted, |problem| reporter.error(problem))
}

/// Shows a program that runs already. What is kept of it goes where a build
/// would have put it, when this folder is a project.
fn watch(program: &str, for_tool: &[String]) -> ExitCode {
    let fail = |problem: &str| eprintln!("error: {problem}");
    let tool = match find_tool() {
        Ok(tool) => tool,
        Err(problem) => {
            fail(&problem);
            return ExitCode::from(1);
        }
    };
    let here = std::env::current_dir().unwrap_or_default();
    let folder = if here.join("lilac.toml").is_file() {
        here.join("build").join("profile")
    } else {
        here.clone()
    };
    if let Err(problem) = std::fs::create_dir_all(&folder) {
        fail(&format!("cannot make {}: {problem}", folder.display()));
        return ExitCode::from(1);
    }
    let mut wanted = for_tool.to_vec();
    wanted.push(format!("--watched={program}"));
    wanted.push(format!("--folder={}", folder.display()));
    wanted.push(format!("--source={}", here.display()));
    start(&tool, &wanted, fail)
}

/// The folder of the program's own code, as debug information has it.
fn code_folder(input: &Path) -> PathBuf {
    let whole = std::path::absolute(input).unwrap_or_else(|_| input.to_path_buf());
    let folder = whole.parent().filter(|_| input.is_file());
    folder.map(Path::to_path_buf).unwrap_or(whole)
}

/// The program that the last `lilac profile` built, beside the new one.
fn last_profiled(new: &Path) -> PathBuf {
    let name = new.file_name().unwrap_or_default().to_string_lossy();
    let name = name.replacen(Purpose::Compare.suffix(), Purpose::Profile.suffix(), 1);
    new.with_file_name(name)
}

/// Runs the tool in place of this program, where a system can do that, so that
/// Ctrl+C is between it and the program it runs.
#[cfg(unix)]
fn start(tool: &Path, args: &[String], fail: impl Fn(&str)) -> ExitCode {
    use std::os::unix::process::CommandExt as _;

    let problem = Command::new(tool).args(args).exec();
    fail(&format!("cannot run {}: {problem}", tool.display()));
    ExitCode::from(1)
}

#[cfg(not(unix))]
fn start(tool: &Path, args: &[String], fail: impl Fn(&str)) -> ExitCode {
    // The tool goes on after Ctrl+C until it has said what it knows.
    let _held = lilac_interrupt::HeldInterrupts::hold();
    match Command::new(tool).args(args).status() {
        Ok(status) => status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from),
        Err(problem) => {
            fail(&format!("cannot run {}: {problem}", tool.display()));
            ExitCode::from(1)
        }
    }
}

/// The tool: beside the linker in an install. In a checkout it is built from its
/// code there, which takes no time when nothing changed.
fn find_tool() -> Result<PathBuf, String> {
    let file = format!("{TOOL}{}", std::env::consts::EXE_SUFFIX);
    let sysroot = link::find_sysroot(
        std::env::var_os(link::SYSROOT_VAR).map(PathBuf::from),
        crate::exe_dir().as_deref(),
        &|path: &Path| path.is_dir(),
    );
    let installed = sysroot.map(|sysroot| sysroot.join("bin").join(&file));
    if let Some(tool) = installed.ok().filter(|tool| tool.is_file()) {
        return Ok(tool);
    }

    let missing = || format!("`{TOOL}` is missing from this install of Lilac");
    let lilac = std::env::current_exe().map_err(|_| missing())?;
    let checkout = std::env::var_os(CHECKOUT_VAR).map(PathBuf::from);
    let project = checkout
        .iter()
        .map(PathBuf::as_path)
        .chain(lilac.ancestors())
        .map(|dir| dir.join(TOOL_PROJECT))
        .find(|project| project.join("lilac.toml").is_file())
        .ok_or_else(missing)?;
    let build_dir = lilac.with_file_name("lilac-tools");
    let built = Command::new(&lilac)
        .args(["build", "-q", "--release"])
        .arg(format!("--build-dir={}", build_dir.display()))
        .arg(&project)
        // A build that begins elsewhere is another one, and would be made again.
        .current_dir(&project)
        .status();
    if built.is_ok_and(|status| status.success()) {
        Ok(build_dir.join("release").join(&file))
    } else {
        Err(format!("cannot build `{}`", project.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn flags_go_to_the_build_or_the_tool() {
        let asked = parse_flags(&args(&["game", "--seconds=2.5", "--runs=5", "--compare"]));
        let wanted = Asked {
            compare: true,
            before: None,
            watched: None,
            only_builds: false,
            for_tool: args(&["--seconds=2.5", "--runs=5"]),
            for_build: args(&["game"]),
        };
        assert_eq!(asked, Ok(wanted));
        for wrong in [
            "--runs=0",
            "--runs=2.5",
            "--seconds=",
            "--after=-1",
            "--seconds=inf",
        ] {
            assert!(parse_flags(&args(&[wrong])).is_err(), "{wrong}");
        }
        for wrong in ["-o", "--emit=library", "--compare=", "--live="] {
            assert!(parse_flags(&args(&[wrong])).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_program_that_runs_already_needs_no_build() {
        let asked = parse_flags(&args(&["--live=2000", "--seconds=3"])).expect("is right");
        assert_eq!(asked.watched.as_deref(), Some("2000"));
        assert!(asked.for_build.is_empty());
        for wrong in [
            &["--live=game", "game"][..],
            &["--live=game", "--runs=5"],
            &["--live=game", "--compare"],
            &["--live", "--compare"],
        ] {
            assert!(parse_flags(&args(wrong)).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_build_alone_goes_with_nothing_that_runs() {
        let asked = parse_flags(&args(&["--build-only", "game", "-q"])).expect("is right");
        assert!(asked.only_builds);
        assert_eq!(asked.for_build, args(&["game", "-q"]));
        for other in [
            "--compare",
            "--compare=game",
            "--live",
            "--live=game",
            "--runs=5",
            "--seconds=5",
            "--after=5",
        ] {
            let problem = parse_flags(&args(&["--build-only", other])).expect_err(other);
            assert!(problem.contains("`--build-only` runs nothing"), "{problem}");
        }
    }

    #[test]
    fn a_build_is_release_with_names() {
        assert_eq!(
            build_flags(&args(&["--mode=debug"]), Os::Windows),
            args(&["--release", "--mode=debug", "--debug-info=on"])
        );
        assert_eq!(
            build_flags(&[], Os::Linux),
            args(&["--release", "--frame-pointers=on", "--debug-info=on"])
        );
    }

    #[test]
    fn it_compares_with_the_last_one() {
        assert_eq!(
            last_profiled(Path::new("build/release/a-profile-new.exe")),
            Path::new("build/release/a-profile.exe")
        );
    }
}
