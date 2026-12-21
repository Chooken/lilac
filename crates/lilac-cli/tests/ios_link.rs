//! An iOS app builds for each iOS triple (`docs/ios-plan.md`): a program
//! using `Standard.Os` and `Standard.Io` compiles, links against an SDK
//! with the development sysroot's `lld`, and lands in `<name>.app` with
//! its `Info.plist`. The SDK is a stand-in, passed as `SDKROOT`: a
//! `libSystem.tbd` exporting what Standard imports from `libSystem` on
//! macOS (the two systems export the same functions) and what the backend
//! calls, plus a `libobjc.tbd`.
//!
//! Signing needs Apple's `codesign` and, for a device, a provisioning
//! profile, so away from a Mac (or without a profile) the build stops
//! there: the test then checks that it failed at signing and nothing
//! earlier.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

/// Each iOS triple, the SDK folder it builds against, and the `.tbd`
/// target names of its libraries.
const TARGETS: [(&str, &str, &str); 3] = [
    ("aarch64-apple-ios", "iPhoneOS18.0.sdk", "arm64-ios"),
    (
        "aarch64-apple-ios-simulator",
        "iPhoneSimulator18.0.sdk",
        "arm64-ios-simulator",
    ),
    (
        "x86_64-apple-ios-simulator",
        "iPhoneSimulator18.0.sdk",
        "x86_64-ios-simulator",
    ),
];

const PROGRAM: &str = "using Standard
using Standard.Io as Io
using Standard.Os as Os

main: function () nothing {
    Io.print_line($\"thread {Os.current_thread_id()}\")
    if Os.monotonic_nanos() == 0x0 {
        Io.print_line(\"no clock\")
    }
}
";

/// The link names of the `extern`s declared in the `*.lilac` files of
/// `folder` (not its subfolders): `name: extern function`, or `name:
/// extern "symbol" function`.
fn externs(folder: &str) -> Vec<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(folder);
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("reads the namespace folder") {
        let path = entry.expect("reads an entry").path();
        if path.extension().is_none_or(|ext| ext != "lilac") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("reads a source file");
        for line in text.lines() {
            let Some((name, rest)) = line.split_once(": extern ") else {
                continue;
            };
            let symbol = rest
                .strip_prefix('"')
                .and_then(|quoted| quoted.split_once('"'))
                .map_or(name, |(symbol, _)| symbol);
            names.push(symbol.trim().to_owned());
        }
    }
    names
}

/// A stand-in SDK at `dir/<sdk>` whose libraries export to `tbd_target`.
fn stub_sdk(dir: &Path, sdk: &str, tbd_target: &str) -> PathBuf {
    let root = dir.join(sdk);
    let lib = root.join("usr").join("lib");
    std::fs::create_dir_all(&lib).expect("creates the SDK");
    let mut symbols: Vec<String> = ["lib/Standard/Os", "lib/Standard/Os/MacOs"]
        .iter()
        .flat_map(|folder| externs(folder))
        .map(|name| format!("_{name}"))
        .collect();
    let darwin = lilac_driver::Target::parse("aarch64-apple-darwin")
        .expect("a target")
        .link_info()
        .expect("links");
    for (_, runtime) in darwin.runtime_imports {
        symbols.extend(runtime.iter().map(|symbol| (*symbol).to_owned()));
    }
    symbols.sort();
    symbols.dedup();
    let system = format!(
        "--- !tapi-tbd\ntbd-version:     4\ntargets:         [ {tbd_target} ]\n\
         install-name:    '/usr/lib/libSystem.B.dylib'\ncurrent-version: 1345\nexports:\n  \
         - targets:         [ {tbd_target} ]\n    symbols:         [ {} ]\n...\n",
        symbols.join(", ")
    );
    std::fs::write(lib.join("libSystem.tbd"), system).expect("writes libSystem.tbd");
    let objc = format!(
        "--- !tapi-tbd\ntbd-version:     4\ntargets:         [ {tbd_target} ]\n\
         install-name:    '/usr/lib/libobjc.A.dylib'\ncurrent-version: 228\nexports:\n  \
         - targets:         [ {tbd_target} ]\n    symbols:         [ _objc_msgSend ]\n...\n"
    );
    std::fs::write(lib.join("libobjc.tbd"), objc).expect("writes libobjc.tbd");
    root
}

#[test]
fn ios_apps_link_and_bundle() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let standard = std::path::absolute(standard).expect("absolute");
    let failures: Vec<String> = support::parallel(&TARGETS, |(triple, sdk, tbd_target)| {
        let dir =
            std::env::temp_dir().join(format!("lilac-ios-link-{}-{triple}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).expect("creates the project");
        std::fs::write(dir.join("src").join("main.lilac"), PROGRAM).expect("writes the program");
        std::fs::write(
            dir.join("lilac.toml"),
            format!(
                "[project]\nname = \"hello\"\nroot = \"src\"\n\
                 [libraries]\nStandard = '{}'\n\
                 [ios]\nbundle-id = \"com.example.hello\"\n",
                standard.display()
            ),
        )
        .expect("writes the manifest");
        let sdk_root = stub_sdk(&dir, sdk, tbd_target);
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["build", "-q", &format!("--target={triple}")])
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot)
            .env("SDKROOT", &sdk_root)
            .env("NO_COLOR", "1")
            .output()
            .expect("runs lilac");
        let stderr = String::from_utf8_lossy(&out.stderr);
        let app = dir
            .join("build")
            .join(triple)
            .join("debug")
            .join("hello.app");
        let exe = std::fs::read(app.join("hello")).unwrap_or_default();
        let plist = std::fs::read_to_string(app.join("Info.plist")).unwrap_or_default();
        let signing = stderr.contains("codesign") || stderr.contains("provisioning profile");
        let problem = if exe.get(..4) != Some(&[0xcf, 0xfa, 0xed, 0xfe][..]) {
            Some("no 64-bit Mach-O executable in the app")
        } else if !plist.contains("<string>com.example.hello</string>") {
            Some("no Info.plist naming the bundle")
        } else if !out.status.success() && !signing {
            Some("failed before signing")
        } else {
            None
        };
        let _ = std::fs::remove_dir_all(&dir);
        problem.map(|problem| format!("{triple}: {problem}\n{stderr}"))
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
