//! Linking for `lilac build`: finding the linker and building its command
//! line.
//!
//! Native mode runs the `lld` shipped in the sysroot with a fixed command
//! line per [`LinkFlavor`]; nothing is looked up on the machine. `--libc` mode
//! links through a C compiler driver (`--linker`, `LILAC_LINKER`, else `cc`
//! or `clang` on `PATH`) with C's startup code. Discovery takes the
//! environment and an exists-check as arguments, so it is unit-tested
//! without touching the machine.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use lilac_driver::{LinkFlavor, LinkInfo};

/// The sysroot environment override.
pub const SYSROOT_VAR: &str = "LILAC_SYSROOT";
/// The `--libc` linker environment override.
pub const LINKER_VAR: &str = "LILAC_LINKER";

/// Finds the sysroot: `LILAC_SYSROOT`, else `<exe dir>/../lib/lilac`.
pub fn find_sysroot(
    env_sysroot: Option<PathBuf>,
    exe_dir: Option<&Path>,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<PathBuf, String> {
    if let Some(dir) = env_sysroot {
        return if exists(&dir) {
            Ok(dir)
        } else {
            Err(format!(
                "{SYSROOT_VAR} is set to {}, which does not exist",
                dir.display()
            ))
        };
    }
    let bundled = exe_dir.map(|dir| dir.join("..").join("lib").join("lilac"));
    match bundled {
        Some(dir) if exists(&dir) => Ok(dir),
        _ => Err(format!(
            "cannot find the Lilac sysroot; looked in {SYSROOT_VAR} and {}",
            bundled.map_or_else(
                || "<lilac dir>/../lib/lilac".to_owned(),
                |dir| dir.display().to_string()
            )
        )),
    }
}

/// Finds the C compiler driver for `--libc`: `flag` (`--linker`), else
/// `LILAC_LINKER`, else `cc` then `clang` on `PATH`.
pub fn find_driver(
    flag: Option<&Path>,
    env_linker: Option<PathBuf>,
    path_var: Option<&OsStr>,
    exists: &dyn Fn(&Path) -> bool,
) -> Result<PathBuf, String> {
    if let Some(path) = flag {
        return Ok(path.to_owned());
    }
    if let Some(path) = env_linker {
        return Ok(path);
    }
    let dirs: Vec<PathBuf> = path_var
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    for name in ["cc", "clang"] {
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        if let Some(found) = dirs.iter().map(|dir| dir.join(&file)).find(|p| exists(p)) {
            return Ok(found);
        }
    }
    Err(format!(
        "--libc needs a C compiler to link; none found (looked at --linker, {LINKER_VAR}, and `cc`/`clang` on PATH)"
    ))
}

/// What a native link adds to the target's facts.
pub struct Native<'a> {
    /// The architecture's name (`Arch::as_str`).
    pub arch: &'a str,
    /// The import stubs written for the program (`stubs::write`).
    pub stubs: &'a [PathBuf],
    /// The linker script (`link.script`), for an ELF link.
    pub script: Option<&'a Path>,
    /// The entry symbol (`link.entry`), in place of
    /// `LinkInfo::entry_symbol`.
    pub entry: Option<&'a str>,
    /// Whether to link a shared library (`build.emit = "library"`), which
    /// has no entry.
    pub library: bool,
    /// Whether the objects hold debug information to keep: on Windows the
    /// linker gathers it into a PDB beside the program. ELF keeps it in the
    /// program, and Mach-O leaves it in the objects, which the program
    /// names.
    pub debug: bool,
    /// Where the PDB goes, when not beside the program under its name
    /// ([`free_pdb`]).
    pub pdb: Option<&'a Path>,
    /// The `.natvis` files to put in the PDB.
    pub natvis: &'a [PathBuf],
}

/// Where a rebuilt library's PDB can go: `name.pdb`, unless a debugger on the
/// program that loaded the last one keeps it open; then `name.1.pdb`, or the
/// next free number. Those nothing keeps open any more are removed.
pub fn free_pdb(library: &Path) -> PathBuf {
    let usual = library.with_extension("pdb");
    let numbered = |number: u32| library.with_extension(format!("{number}.pdb"));
    for number in 1..=MOST_PDBS {
        // One held stays.
        let _ = std::fs::remove_file(numbered(number));
    }
    let is_free =
        |path: &Path| !path.exists() || std::fs::OpenOptions::new().write(true).open(path).is_ok();
    if is_free(&usual) {
        return usual;
    }
    let mut free = (1..=MOST_PDBS).map(numbered).filter(|pdb| !pdb.exists());
    free.next().unwrap_or(usual)
}

/// The most PDBs [`free_pdb`] keeps beside the first: one per version a
/// debugger still holds.
const MOST_PDBS: u32 = 32;

/// Asks an ELF linker for a build id of 20 bytes made from the file's
/// contents, so that the same code gives the same file. `fast` has 8 bytes,
/// and what reads them wants 16 (`CodeFile.identity`).
pub const BUILD_ID: &str = "--build-id=sha1";

/// The arguments for a native link with the sysroot's `lld`: the object
/// files, then the import stubs written for them (`stubs::write`).
pub fn native_args(
    info: &LinkInfo,
    native: &Native<'_>,
    objects: &[PathBuf],
    exe: &Path,
    link_args: &[String],
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-flavor".into(), info.flavor.lld_flavor().into()];
    args.extend(objects.iter().map(OsString::from));
    args.extend(native.stubs.iter().map(OsString::from));
    let entry = native.entry.unwrap_or(info.entry_symbol);
    let file_name = exe
        .file_name()
        .map_or_else(OsString::new, OsStr::to_os_string);
    match info.flavor {
        LinkFlavor::Coff => {
            if native.library {
                // lld writes the import library beside it (`name.lib`).
                args.push("/dll".into());
                args.push("/noentry".into());
            } else {
                args.push(format!("/entry:{entry}").into());
                args.push("/subsystem:console".into());
            }
            args.push("/nodefaultlib".into());
            if native.debug {
                args.push("/debug".into());
            }
            if let Some(pdb) = native.pdb {
                let mut to = OsString::from("/pdb:");
                to.push(pdb);
                args.push(to);
            }
            for file in native.natvis {
                let mut natvis = OsString::from("/natvis:");
                natvis.push(file);
                args.push(natvis);
            }
            let mut out = OsString::from("/out:");
            out.push(exe);
            args.push(out);
        }
        LinkFlavor::Elf => {
            if native.library {
                // What it calls in the C library binds to the loading
                // program's.
                args.extend(["-shared".into(), "-soname".into(), file_name]);
            } else {
                match info.dynamic_linker {
                    Some(loader) if link_args.iter().any(|arg| is_shared_library(arg)) => {
                        args.extend(["-dynamic-linker".into(), loader.into()]);
                    }
                    _ => args.push("-static".into()),
                }
            }
            if info.build_id {
                args.push(BUILD_ID.into());
            }
            if let Some(script) = native.script {
                args.extend(["-T".into(), script.into()]);
            }
            if !native.library {
                args.extend(["-e".into(), entry.into()]);
            }
            args.extend(["-o".into(), exe.into()]);
        }
        LinkFlavor::MachO => {
            let arch = if native.arch == "aarch64" {
                "arm64"
            } else {
                native.arch
            };
            args.extend(["-arch".into(), arch.into()]);
            args.extend([
                "-platform_version".into(),
                "macos".into(),
                "11.0".into(),
                "11.0".into(),
            ]);
            if native.library {
                let mut name = OsString::from("@rpath/");
                name.push(file_name);
                args.extend(["-dylib".into(), "-install_name".into(), name]);
            } else {
                args.extend(["-e".into(), format!("_{entry}").into()]);
            }
            args.extend(["-o".into(), exe.into()]);
        }
    }
    args.extend(link_args.iter().map(OsString::from));
    args
}

/// Whether a link argument names a shared library (`libfoo.so`,
/// `libfoo.so.1`, or `-lfoo`), which makes an ELF executable dynamically
/// linked: the loader then brings in the libraries it depends on, `libc.so`
/// among them.
fn is_shared_library(arg: &str) -> bool {
    arg.starts_with("-l")
        || arg.contains(".so.")
        || Path::new(arg).extension().is_some_and(|ext| ext == "so")
}

/// The arguments for a `--libc` link through a C compiler driver. `cross` is
/// the target triple when it differs from the host; `libs` are the
/// target's `LinkInfo::libc_libs`, passed as `-l` last, since a static
/// library in `link_args` may need them.
pub fn libc_args(
    objects: &[PathBuf],
    exe: &Path,
    cross: Option<&str>,
    libs: &[&str],
    link_args: &[String],
) -> Vec<OsString> {
    let mut args: Vec<OsString> = objects.iter().map(OsString::from).collect();
    args.extend(["-o".into(), exe.into()]);
    if let Some(triple) = cross {
        args.push(format!("--target={triple}").into());
    }
    args.extend(link_args.iter().map(OsString::from));
    args.extend(libs.iter().map(|lib| OsString::from(format!("-l{lib}"))));
    args
}

/// Renders a command line for messages.
pub fn render(program: &Path, args: &[OsString]) -> String {
    let mut line = program.display().to_string();
    for arg in args {
        line.push(' ');
        let arg = arg.to_string_lossy();
        if arg.contains(' ') {
            line.push('"');
            line.push_str(&arg);
            line.push('"');
        } else {
            line.push_str(&arg);
        }
    }
    line
}

/// Runs the linker, in `dir` when given (a manifest's folder, so relative
/// link arguments are relative to it). `Err` carries the message to print.
pub fn run(program: &Path, args: &[OsString], dir: Option<&Path>) -> Result<(), String> {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let output = command
        .output()
        .map_err(|err| format!("cannot run linker {}: {err}", program.display()))?;
    if output.status.success() {
        return Ok(());
    }
    let mut message = String::from_utf8_lossy(&output.stderr).into_owned();
    message.push_str(&String::from_utf8_lossy(&output.stdout));
    Err(format!(
        "linking failed ({})\n{}\n  command: {}",
        output.status,
        message.trim_end(),
        render(program, args)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lilac_driver::Target;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn strings(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn info(triple: &str) -> LinkInfo {
        Target::parse(triple)
            .expect("triple")
            .link_info()
            .expect("links")
    }

    #[test]
    fn sysroot_prefers_env_then_exe_dir() {
        let yes = |_: &Path| true;
        let no = |_: &Path| false;
        let env = Some(PathBuf::from("/sys"));
        assert_eq!(
            find_sysroot(env.clone(), Some(Path::new("/bin")), &yes),
            Ok(PathBuf::from("/sys"))
        );
        assert!(find_sysroot(env, None, &no)
            .unwrap_err()
            .contains("does not exist"));
        assert_eq!(
            find_sysroot(None, Some(Path::new("/opt/lilac")), &yes),
            Ok(Path::new("/opt/lilac").join("..").join("lib").join("lilac"))
        );
        let err = find_sysroot(None, Some(Path::new("/opt/lilac")), &no).unwrap_err();
        assert!(err.contains(SYSROOT_VAR) && err.contains("lib"), "{err}");
    }

    #[test]
    fn driver_prefers_flag_then_env_then_path() {
        let yes = |_: &Path| true;
        let flag = Path::new("/my/cc");
        assert_eq!(
            find_driver(Some(flag), Some(PathBuf::from("/env/cc")), None, &yes),
            Ok(flag.to_owned())
        );
        assert_eq!(
            find_driver(None, Some(PathBuf::from("/env/cc")), None, &yes),
            Ok(PathBuf::from("/env/cc"))
        );
        let path = std::env::join_paths([Path::new("/a"), Path::new("/b")]).expect("joins");
        let clang = format!("clang{}", std::env::consts::EXE_SUFFIX);
        let only_clang_in_b = |p: &Path| p == Path::new("/b").join(&clang);
        assert_eq!(
            find_driver(None, None, Some(&path), &only_clang_in_b),
            Ok(Path::new("/b").join(&clang))
        );
        let err = find_driver(None, None, Some(&path), &|_| false).unwrap_err();
        assert!(err.contains(LINKER_VAR), "{err}");
    }

    #[test]
    fn coff_native_command() {
        let args = native_args(
            &info("x86_64-pc-windows-msvc"),
            &Native {
                arch: "x86_64",
                stubs: &paths(&["kernel32.lib"]),
                script: None,
                entry: None,
                library: false,
                debug: false,
                pdb: None,
                natvis: &[],
            },
            &[PathBuf::from("o.obj")],
            Path::new("o.exe"),
            &["extra.lib".to_owned()],
        );
        assert_eq!(
            strings(&args),
            [
                "-flavor",
                "link",
                "o.obj",
                "kernel32.lib",
                "/entry:.lilac.native_entry",
                "/subsystem:console",
                "/nodefaultlib",
                "/out:o.exe",
                "extra.lib",
            ]
        );
    }

    #[test]
    fn elf_native_command() {
        let args = native_args(
            &info("x86_64-unknown-linux-gnu"),
            &Native {
                arch: "x86_64",
                stubs: &[],
                script: None,
                entry: None,
                library: false,
                debug: false,
                pdb: None,
                natvis: &[],
            },
            &[PathBuf::from("o.o")],
            Path::new("o"),
            &[],
        );
        assert_eq!(
            strings(&args),
            [
                "-flavor",
                "gnu",
                "o.o",
                "-static",
                "--build-id=sha1",
                "-e",
                ".lilac.native_entry",
                "-o",
                "o"
            ]
        );
    }

    /// A machine with no OS links a static ELF; a linker script and
    /// another entry symbol are passed on.
    #[test]
    fn no_os_native_command() {
        let args = native_args(
            &info("aarch64-unknown-none"),
            &Native {
                arch: "aarch64",
                stubs: &[],
                script: Some(Path::new("virt.ld")),
                entry: Some("boot"),
                library: false,
                debug: false,
                pdb: None,
                natvis: &[],
            },
            &[PathBuf::from("o.o")],
            Path::new("o"),
            &[],
        );
        assert_eq!(
            strings(&args),
            ["-flavor", "gnu", "o.o", "-static", "-T", "virt.ld", "-e", "boot", "-o", "o"]
        );
    }

    /// A shared library has no entry: a DLL with lld's import library, a
    /// `.so` named for its loader, a dylib found through `@rpath`.
    #[test]
    fn library_native_commands() {
        let link = |triple: &str, arch: &str, out: &str| {
            let args = native_args(
                &info(triple),
                &Native {
                    arch,
                    stubs: &[],
                    script: None,
                    entry: None,
                    library: true,
                    debug: false,
                    pdb: None,
                    natvis: &[],
                },
                &[PathBuf::from("o.o")],
                Path::new(out),
                &[],
            );
            strings(&args)
        };
        assert_eq!(
            link("x86_64-pc-windows-msvc", "x86_64", "p.dll"),
            [
                "-flavor",
                "link",
                "o.o",
                "/dll",
                "/noentry",
                "/nodefaultlib",
                "/out:p.dll"
            ]
        );
        assert_eq!(
            link("x86_64-unknown-linux-gnu", "x86_64", "out/libp.so"),
            [
                "-flavor",
                "gnu",
                "o.o",
                "-shared",
                "-soname",
                "libp.so",
                "--build-id=sha1",
                "-o",
                "out/libp.so"
            ]
        );
        assert_eq!(
            link("aarch64-apple-darwin", "aarch64", "libp.dylib"),
            [
                "-flavor",
                "darwin",
                "o.o",
                "-arch",
                "arm64",
                "-platform_version",
                "macos",
                "11.0",
                "11.0",
                "-dylib",
                "-install_name",
                "@rpath/libp.dylib",
                "-o",
                "libp.dylib"
            ]
        );
    }

    /// A shared library makes the executable dynamically linked, naming the
    /// loader; static archives and other flags do not.
    #[test]
    fn elf_links_shared_libraries_dynamically() {
        let link = |extra: &[&str]| {
            let extra: Vec<String> = extra.iter().map(|arg| (*arg).to_owned()).collect();
            let args = native_args(
                &info("aarch64-unknown-linux-gnu"),
                &Native {
                    arch: "aarch64",
                    stubs: &[],
                    script: None,
                    entry: None,
                    library: false,
                    debug: false,
                    pdb: None,
                    natvis: &[],
                },
                &[PathBuf::from("o.o")],
                Path::new("o"),
                &extra,
            );
            strings(&args)
        };
        for shared in [&["libgreet.so"][..], &["-L.", "-lgreet"], &["libz.so.1"]] {
            let args = link(shared);
            assert!(!args.contains(&"-static".to_owned()), "{args:?}");
            let at = args
                .iter()
                .position(|arg| arg == "-dynamic-linker")
                .expect("names a loader");
            assert_eq!(args[at + 1], "/lib/ld-linux-aarch64.so.1");
        }
        for other in [&["libgreet.a"][..], &["--gc-sections"]] {
            let args = link(other);
            assert!(args.contains(&"-static".to_owned()), "{args:?}");
        }
    }

    #[test]
    fn macho_native_command() {
        let args = native_args(
            &info("aarch64-apple-darwin"),
            &Native {
                arch: "aarch64",
                stubs: &paths(&["libSystem.B.tbd"]),
                script: None,
                entry: None,
                library: false,
                debug: false,
                pdb: None,
                natvis: &[],
            },
            &[PathBuf::from("o.o")],
            Path::new("o"),
            &[],
        );
        assert_eq!(
            strings(&args),
            [
                "-flavor",
                "darwin",
                "o.o",
                "libSystem.B.tbd",
                "-arch",
                "arm64",
                "-platform_version",
                "macos",
                "11.0",
                "11.0",
                "-e",
                "_.lilac.native_entry",
                "-o",
                "o",
            ]
        );
    }

    #[test]
    fn libc_command_host_and_cross() {
        let host = libc_args(
            &[PathBuf::from("o.obj")],
            Path::new("o.exe"),
            None,
            &[],
            &[],
        );
        assert_eq!(strings(&host), ["o.obj", "-o", "o.exe"]);
        let windows = libc_args(
            &[PathBuf::from("o.obj")],
            Path::new("o.exe"),
            None,
            &["synchronization"],
            &[],
        );
        assert_eq!(
            strings(&windows),
            ["o.obj", "-o", "o.exe", "-lsynchronization"]
        );
        let cross = libc_args(
            &[PathBuf::from("o.o")],
            Path::new("o"),
            Some("x86_64-unknown-linux-gnu"),
            &["m"],
            &["libphysics.a".to_owned()],
        );
        assert_eq!(
            strings(&cross),
            [
                "o.o",
                "-o",
                "o",
                "--target=x86_64-unknown-linux-gnu",
                "libphysics.a",
                "-lm"
            ]
        );
    }

    #[test]
    fn render_quotes_spaces() {
        let line = render(Path::new("lld"), &["a b".into(), "c".into()]);
        assert_eq!(line, "lld \"a b\" c");
    }
}
