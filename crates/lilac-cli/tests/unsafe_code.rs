//! Only four files of the compiler may say `unsafe`: the backend's pointer
//! arithmetic, the memory allocator, the functions that C calls, and the call
//! that holds Ctrl+C back on Windows. The workspace lint is `deny`, which an `allow` overrides, so
//! every other crate forbids it, which nothing overrides.

use std::path::{Path, PathBuf};

const FORBID: &str = "#![forbid(unsafe_code)]";
const ALLOW: &str = "allow(unsafe_code)";

/// The crates with such a file.
const MAY_ALLOW: [&str; 4] = [
    "lilac-alloc",
    "lilac-c-api",
    "lilac-codegen-llvm",
    "lilac-interrupt",
];

/// Every `*.rs` file under `dir`.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a folder").flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn four_files_may_say_unsafe() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut allowing = Vec::new();
    for entry in std::fs::read_dir(&crates).expect("crates").flatten() {
        let src = entry.path().join("src");
        if !src.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        for root in ["lib.rs", "main.rs"] {
            let Ok(text) = std::fs::read_to_string(src.join(root)) else {
                continue;
            };
            assert!(
                MAY_ALLOW.contains(&name.as_str()) || text.contains(FORBID),
                "{name}/src/{root} has no `{FORBID}`"
            );
        }
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        for file in files {
            let text = std::fs::read_to_string(&file).expect("reads");
            if text.contains(ALLOW) {
                let file = file.strip_prefix(&src).expect("under src");
                allowing.push(format!("{name}/src/{}", file.display()));
            }
        }
    }
    allowing.sort();
    let wanted = [
        "lilac-alloc/src/lib.rs",
        "lilac-c-api/src/lib.rs",
        "lilac-codegen-llvm/src/address.rs",
        "lilac-interrupt/src/lib.rs",
    ];
    assert_eq!(allowing, wanted);
}
