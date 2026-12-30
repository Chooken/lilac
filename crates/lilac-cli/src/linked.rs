//! What a program is linked with beside its own code, by contents: a test's answer may depend on it
//! (`passed.rs`). A shared library isn't in the program, so another one can take its place
//! with no build at all.
//!
//! What the linker finds by itself, and what the system has, counts as the system's, and is taken as
//! unchanged, as `unchanged.rs` does.

use std::env::VarError;
use std::path::{Path, PathBuf};

use lilac_driver::SystemImport;
use lilac_span::hash::{fingerprint, HashSet};
use lilac_span::parallel;

/// Where to look for libraries, by the variables that say it.
struct Places {
    /// For the linker, after the folders its flags name.
    linking: Vec<PathBuf>,
    /// For the program when it starts, after its own folder.
    running: Vec<PathBuf>,
}

impl Places {
    fn read() -> Self {
        let of = |names: &[&str]| {
            let values = names.iter().filter_map(|name| variable(name));
            values
                .flat_map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
                .filter(|folder| !folder.as_os_str().is_empty())
                .collect::<Vec<_>>()
        };
        if !cfg!(windows) {
            let mut linking = of(&["LIBRARY_PATH"]);
            linking.extend(["/usr/local/lib", "/usr/lib", "/usr/lib64", "/lib"].map(PathBuf::from));
            let triple = format!("{}-linux-gnu", std::env::consts::ARCH);
            linking.push(Path::new("/usr/lib").join(triple));
            return Self {
                linking,
                running: of(&["LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH"]),
            };
        }
        let system = variable("SystemRoot").map(PathBuf::from);
        let is_systems = |folder: &Path| {
            system.as_ref().is_some_and(|system| {
                let folder = folder.to_string_lossy().to_lowercase();
                folder.starts_with(&system.to_string_lossy().to_lowercase())
            })
        };
        let mut running = vec![PathBuf::from(".")];
        running.extend(of(&["PATH"]).into_iter().filter(|dir| !is_systems(dir)));
        Self {
            linking: of(&["LIB", "LIBPATH"]),
            running,
        }
    }
}

fn variable(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(value) => Some(value),
        Err(VarError::NotPresent) => None,
        Err(VarError::NotUnicode(value)) => Some(value.to_string_lossy().into_owned()),
    }
}

/// Every file that the arguments `args` link, from the folder `dir`, and each shared library that `exe` may
/// load, with its name and the fingerprint of what is in it. `imports` are the libraries the
/// build itself wrote import stubs for.
pub fn linked(
    args: &[String],
    imports: &[SystemImport],
    dir: &Path,
    exe: &Path,
) -> Vec<(String, u128)> {
    let own = exe.parent().unwrap_or(Path::new("."));
    let wanted = imports.iter().map(|import| import.library.to_lowercase());
    of_files(&files(args, wanted.collect(), dir, own, &Places::read()))
}

fn of_files(files: &[PathBuf]) -> Vec<(String, u128)> {
    parallel::each(
        files.len(),
        || (),
        |(), index| {
            let bytes = std::fs::read(&files[index]).unwrap_or_default();
            (file_name(&files[index]), fingerprint(&bytes))
        },
    )
}

/// The files, each once, in an order that is the same every time.
fn files(
    args: &[String],
    mut wanted: Vec<String>,
    dir: &Path,
    own: &Path,
    places: &Places,
) -> Vec<PathBuf> {
    let mut found = given(args, dir, places);

    // `wanted` is what the program asks the system for when it starts: the names in an import library on
    // Windows, elsewhere the library's own.
    for file in &found {
        if cfg!(windows) {
            wanted.extend(dll_names(&std::fs::read(file).unwrap_or_default()));
        } else if is_shared(&file_name(file)) {
            wanted.push(file_name(file).to_lowercase());
        }
    }
    for folder in &places.running {
        let mut there = shared_in(&dir.join(folder));
        there.retain(|file| {
            let name = file_name(file).to_lowercase();
            // `libSDL3.so.0` is what `libSDL3.so` asks for.
            wanted
                .iter()
                .any(|wanted| name.starts_with(wanted.as_str()))
        });
        found.extend(there);
    }

    // Those beside the program may be asked for by another library.
    found.extend(shared_in(own));
    let mut known = HashSet::default();
    found.retain(|file| known.insert(file.clone()));
    found
}

/// The files `args` name, and the libraries they name without saying where.
fn given(args: &[String], dir: &Path, places: &Places) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    let mut after_flag = false;
    for arg in args {
        let lower = arg.to_lowercase();
        if after_flag {
            folders.push(dir.join(arg));
            after_flag = false;
        } else if arg == "-L" {
            after_flag = true;
        } else if let Some(folder) = arg.strip_prefix("-L") {
            folders.push(dir.join(folder));
        } else if let Some(flag) = ["/libpath:", "-libpath:"]
            .iter()
            .find(|flag| lower.starts_with(**flag))
        {
            folders.push(dir.join(arg[flag.len()..].trim_matches('"')));
        }
    }
    folders.extend(places.linking.iter().cloned());

    let mut found = Vec::new();
    for arg in args {
        let whole = dir.join(arg);
        if whole.is_file() {
            found.push(whole);
            continue;
        }
        let names = match arg.strip_prefix("-l") {
            Some(name) => ["so", "dylib", "a"]
                .map(|end| format!("lib{name}.{end}"))
                .to_vec(),
            None if !arg.starts_with(['-', '/']) => vec![arg.clone()],
            None => continue,
        };
        let mut there = folders
            .iter()
            .flat_map(|folder| names.iter().map(|name| folder.join(name)));
        found.extend(there.find(|file| file.is_file()));
    }
    found
}

/// The shared libraries in the folder `folder`.
fn shared_in(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    files.retain(|file| is_shared(&file_name(file)) && file.is_file());
    files.sort();
    files
}

fn is_shared(name: &str) -> bool {
    let name = name.to_lowercase();
    [".dll", ".so", ".dylib"]
        .iter()
        .any(|end| name.ends_with(end))
        || name.contains(".so.")
}

/// The names of DLLs that `bytes`, an import library, holds, in small letters. A few that are no names of
/// one do no harm.
fn dll_names(bytes: &[u8]) -> Vec<String> {
    const END: &[u8] = b".dll\0";
    let ends = bytes
        .windows(END.len())
        .enumerate()
        .filter(|(_, part)| part.eq_ignore_ascii_case(END));
    let mut names: Vec<String> = ends
        .map(|(at, _)| {
            let is_name = |byte: &&u8| byte.is_ascii_alphanumeric() || b"-_.+".contains(byte);
            let length = bytes[..at].iter().rev().take_while(is_name).count();
            String::from_utf8_lossy(&bytes[at - length..at + 4]).to_lowercase()
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_is_found_where_the_program_finds_it() {
        let root = std::env::temp_dir().join(format!("lilac-linked-{}", std::process::id()));
        for folder in ["project/libs", "bin", "away"] {
            std::fs::create_dir_all(root.join(folder)).expect("a folder");
        }
        let write = |name: &str, text: &str| {
            std::fs::write(root.join(name), text).expect("a file");
        };
        let (shared, import) = if cfg!(windows) {
            ("Sound.dll", "sound.lib")
        } else {
            ("sound.so", "sound.so")
        };
        write(
            &format!("project/libs/{import}"),
            "!<arch>\0Sound.dll\0play\0",
        );
        write("bin/tool.txt", "1");
        write(&format!("away/{shared}"), "1");
        write("away/other.dll", "1");

        let places = Places {
            linking: Vec::new(),
            running: vec![root.join("away")],
        };
        let find = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            let files = files(
                &args,
                Vec::new(),
                &root.join("project"),
                &root.join("bin"),
                &places,
            );
            of_files(&files)
        };
        let names = |args: &[&str]| -> Vec<String> {
            find(args).into_iter().map(|(name, _)| name).collect()
        };

        let library = format!("libs/{import}");
        assert_eq!(names(&[&library]), [import, shared]);
        assert_eq!(names(&["-Llibs", import]), [import, shared]);
        assert_eq!(names(&["-L", "libs", import]), [import, shared]);
        assert_eq!(names(&["/libpath:libs", import]), [import, shared]);
        assert_eq!(names(&["none.lib", "/debug"]), Vec::<String>::new());

        let first = find(&[&library]);
        assert_eq!(find(&[&library]), first);
        write(&format!("away/{shared}"), "2");
        let second = find(&[&library]);
        assert_ne!(second, first);
        // One beside the program, which any library may load.
        write("bin/helper.dll", "1");
        assert_ne!(find(&[&library]), second);
        std::fs::remove_dir_all(&root).expect("it goes");
    }

    #[test]
    fn dll_names_are_read_from_an_import_library() {
        let bytes = b"\x01\0SDL_Init\0SDL3.dll\0\0api-ms-win-core-x-l1.DLL\0a.dllx\0";
        assert_eq!(dll_names(bytes), ["api-ms-win-core-x-l1.dll", "sdl3.dll"]);
    }
}
