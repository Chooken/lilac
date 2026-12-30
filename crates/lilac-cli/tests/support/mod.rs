//! Toolchain lookup and building shared by the integration tests.

// Each test binary uses its own subset.
#![allow(dead_code)]

use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Builds `source` (a file or a project folder) as `exe` with `lilac build
/// --libc`, `Standard` mounted for the platform hooks and `clang` as the
/// linker, then runs it. `args` are extra build flags (`--mode=release`).
/// The build folder is `exe`'s name with `.build`, beside it, so builds
/// running at once never share an object file.
pub fn build_and_run(clang: &Path, source: &Path, exe: &Path, args: &[&str]) -> Output {
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let build = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q", "--libc"])
        .arg(format!("--lib=Standard={}", standard.display()))
        .arg(format!(
            "--build-dir={}",
            exe.with_extension("build").display()
        ))
        .args(args)
        .arg("-o")
        .arg(exe)
        .arg(source)
        .env("LILAC_LINKER", clang)
        .output()
        .expect("runs lilac build");
    assert!(
        build.status.success(),
        "{} failed to build:\n{}",
        source.display(),
        String::from_utf8_lossy(&build.stderr)
    );
    Command::new(exe).output().expect("runs the executable")
}

/// Locates the toolchain `clang`: `%LLVM_SYS_181_PREFIX%\bin\clang[.exe]`, else
/// `clang` on `PATH`. `None` when neither runs.
pub fn clang() -> Option<PathBuf> {
    if let Ok(prefix) = std::env::var("LLVM_SYS_181_PREFIX") {
        let name = format!("clang{}", std::env::consts::EXE_SUFFIX);
        let candidate = Path::new(&prefix).join("bin").join(name);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    let path = PathBuf::from("clang");
    Command::new(&path)
        .arg("--version")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|_| path)
}

/// A development sysroot for native builds (`LILAC_SYSROOT`): the LLVM
/// tree's `lld` as `bin/lld`, under cargo's test scratch folder (a build
/// writes its own import stubs). `None` when the LLVM tree has no `lld`.
pub fn sysroot() -> Option<PathBuf> {
    // Once in each test binary: its tests run at the same time.
    static SYSROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
    SYSROOT.get_or_init(make_sysroot).clone()
}

fn make_sysroot() -> Option<PathBuf> {
    let prefix = std::env::var_os("LLVM_SYS_181_PREFIX")?;
    let lld_name = format!("lld{}", std::env::consts::EXE_SUFFIX);
    let lld = Path::new(&prefix).join("bin").join(&lld_name);
    if !lld.is_file() {
        return None;
    }
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sysroot");
    place_lld(&lld, &root.join("bin").join(lld_name))?;
    Some(root)
}

/// Puts `lld` at `dest`. On Unix it is a symbolic link: an LLVM tree's `lld`
/// may load `@rpath/libLLVM.dylib` from beside itself (Homebrew's does), which
/// only its own location finds.
fn place_lld(lld: &Path, dest: &Path) -> Option<()> {
    #[cfg(unix)]
    {
        if std::fs::read_link(dest).is_ok_and(|target| target == lld) {
            return Some(());
        }
        std::fs::create_dir_all(dest.parent()?).ok()?;
        let tmp = dest.with_extension(format!("{}.tmp", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        std::os::unix::fs::symlink(lld, &tmp).ok()?;
        if std::fs::rename(&tmp, dest).is_err() {
            let _ = std::fs::remove_file(&tmp);
            std::fs::metadata(dest).ok()?;
        }
        Some(())
    }
    #[cfg(not(unix))]
    place(lld, dest)
}

/// Puts a copy of `src` at `dest` (a hard link when possible), unless a file
/// of the same size is already there. Test binaries run in parallel, so the
/// copy goes to a unique temporary name first and is renamed into place.
fn place(src: &Path, dest: &Path) -> Option<()> {
    let size = std::fs::metadata(src).ok()?.len();
    if std::fs::metadata(dest).is_ok_and(|meta| meta.len() == size) {
        return Some(());
    }
    std::fs::create_dir_all(dest.parent()?).ok()?;
    let tmp = dest.with_extension(format!("{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    if std::fs::hard_link(src, &tmp).is_err() {
        std::fs::copy(src, &tmp).ok()?;
    }
    if std::fs::rename(&tmp, dest).is_err() {
        let _ = std::fs::remove_file(&tmp);
        // Another test binary placed it first.
        std::fs::metadata(dest).ok()?;
    }
    Some(())
}

/// The flags of a build called `mode`: `native` is a Release one for this
/// machine's processor.
pub fn mode_flags(mode: &str) -> Vec<String> {
    if mode == "native" {
        vec!["--release".to_owned(), "--cpu=native".to_owned()]
    } else {
        vec![format!("--mode={mode}")]
    }
}

/// Runs `work` on every item, on as many threads as the machine has
/// cores, and returns the results in the items' order. Most of the
/// integration tests' time is `lilac build`s and runs, which are
/// independent processes. A panic in `work` is raised again here once the
/// other workers stop.
pub fn parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism()
        .map_or(4, NonZero::get)
        .clamp(1, items.len().max(1));
    let mut results: Vec<Option<R>> = items.iter().map(|_| None).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(index) else { break };
                        done.push((index, work(item)));
                    }
                    done
                })
            })
            .collect();
        let mut panic = None;
        for handle in handles {
            match handle.join() {
                Ok(done) => {
                    for (index, result) in done {
                        results[index] = Some(result);
                    }
                }
                Err(payload) => panic = Some(payload),
            }
        }
        if let Some(payload) = panic {
            std::panic::resume_unwind(payload);
        }
    });
    results
        .into_iter()
        .map(|result| result.expect("every item ran"))
        .collect()
}
