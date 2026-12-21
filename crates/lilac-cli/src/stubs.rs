//! The import stubs a native link reads, written for each build from what
//! the program imports (`lilac_driver::Session::imports`) and what the
//! backend's own code calls (`LinkInfo::runtime_imports`): a COFF import
//! library per Windows DLL and a text stub (`.tbd`) per Apple dylib. They
//! list exactly the symbols in use, so no stub is kept by hand.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lilac_driver::{Arch, LinkInfo, SystemImport, Target};
use lilac_manifest::ImportKind;

/// Writes the stubs for `imports` and `info`'s runtime imports into `dir`
/// and returns their paths, in the order the link takes them.
pub fn write(
    imports: &[SystemImport],
    info: &LinkInfo,
    target: Target,
    dir: &Path,
) -> Result<Vec<PathBuf>, String> {
    let mut libraries: BTreeMap<&str, (ImportKind, Vec<String>)> = BTreeMap::new();
    for (library, symbols) in info.runtime_imports {
        let Some(kind) = ImportKind::of(library) else {
            continue;
        };
        let entry = libraries.entry(library).or_insert((kind, Vec::new()));
        entry
            .1
            .extend(symbols.iter().map(|symbol| (*symbol).to_owned()));
    }
    for import in imports {
        let entry = libraries
            .entry(&import.library)
            .or_insert((import.kind, Vec::new()));
        // Mach-O spells a C symbol with a leading `_`.
        let prefix = if import.kind == ImportKind::Dylib {
            "_"
        } else {
            ""
        };
        entry.1.extend(
            import
                .symbols
                .iter()
                .map(|symbol| format!("{prefix}{symbol}")),
        );
    }
    if libraries.is_empty() {
        return Ok(Vec::new());
    }
    std::fs::create_dir_all(dir)
        .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    let mut paths = Vec::new();
    for (library, (kind, mut symbols)) in libraries {
        symbols.sort();
        symbols.dedup();
        let file = Path::new(library).file_name().map_or_else(
            || library.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let stem = file
            .rsplit_once('.')
            .map_or(file.as_str(), |(stem, _)| stem);
        let (path, bytes) = match kind {
            ImportKind::Dll => {
                let machine = match target.arch {
                    Arch::Aarch64 => MACHINE_ARM64,
                    _ => MACHINE_AMD64,
                };
                (
                    dir.join(format!("{stem}.lib")),
                    import_library(library, machine, &symbols),
                )
            }
            ImportKind::Dylib => {
                let arch = match target.arch {
                    Arch::Aarch64 => "arm64",
                    _ => "x86_64",
                };
                (
                    dir.join(format!("{stem}.tbd")),
                    text_stub(library, &format!("{arch}-macos"), &symbols).into_bytes(),
                )
            }
        };
        std::fs::write(&path, bytes)
            .map_err(|err| format!("cannot write {}: {err}", path.display()))?;
        paths.push(path);
    }
    Ok(paths)
}

/// `IMAGE_FILE_MACHINE_AMD64`.
pub const MACHINE_AMD64: u16 = 0x8664;
/// `IMAGE_FILE_MACHINE_ARM64`.
pub const MACHINE_ARM64: u16 = 0xAA64;

/// A COFF import library for `dll`: an archive of one short import object
/// per symbol (a function imported by name), with both linker members, as
/// the PE format describes them. `symbols` are sorted.
#[must_use]
pub fn import_library(dll: &str, machine: u16, symbols: &[String]) -> Vec<u8> {
    // A member name past 15 bytes goes in the long-names member; every
    // member is named after the DLL.
    let long = dll.len() > 15;
    let member_name = if long {
        "/0".to_owned()
    } else {
        format!("{dll}/")
    };
    let objects: Vec<Vec<u8>> = symbols
        .iter()
        .enumerate()
        .map(|(hint, symbol)| short_import(machine, dll, symbol, hint))
        .collect();
    // Each object defines the symbol and its `__imp_` pointer.
    let defined: Vec<(String, usize)> = symbols
        .iter()
        .enumerate()
        .flat_map(|(index, symbol)| [(symbol.clone(), index), (format!("__imp_{symbol}"), index)])
        .collect();
    let mut by_name = defined.clone();
    by_name.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let first_size = 4 + 4 * defined.len() + names_size(&defined);
    let second_size = 4 + 4 * objects.len() + 4 + 2 * defined.len() + names_size(&defined);
    let long_names = format!("{dll}/\n");
    let mut at = 8 + padded(60 + first_size) + padded(60 + second_size);
    if long {
        at += padded(60 + long_names.len());
    }
    let mut offsets = Vec::with_capacity(objects.len());
    for object in &objects {
        offsets.push(u32::try_from(at).expect("an import library under 4 GiB"));
        at += padded(60 + object.len());
    }
    let mut first = Vec::with_capacity(first_size);
    first.extend_from_slice(&count(defined.len()).to_be_bytes());
    for (_, index) in &defined {
        first.extend_from_slice(&offsets[*index].to_be_bytes());
    }
    for (name, _) in &defined {
        first.extend_from_slice(name.as_bytes());
        first.push(0);
    }
    let mut second = Vec::with_capacity(second_size);
    second.extend_from_slice(&count(objects.len()).to_le_bytes());
    for offset in &offsets {
        second.extend_from_slice(&offset.to_le_bytes());
    }
    second.extend_from_slice(&count(by_name.len()).to_le_bytes());
    for (_, index) in &by_name {
        let member = u16::try_from(index + 1).expect("under 65,535 imports");
        second.extend_from_slice(&member.to_le_bytes());
    }
    for (name, _) in &by_name {
        second.extend_from_slice(name.as_bytes());
        second.push(0);
    }
    let mut out = b"!<arch>\n".to_vec();
    member(&mut out, "/", &first);
    member(&mut out, "/", &second);
    if long {
        member(&mut out, "//", long_names.as_bytes());
    }
    for object in &objects {
        member(&mut out, &member_name, object);
    }
    out
}

/// A short import object (`IMPORT_OBJECT_HEADER` and its two names): the
/// code symbol `symbol` of `dll`, imported by its name.
fn short_import(machine: u16, dll: &str, symbol: &str, hint: usize) -> Vec<u8> {
    const IMPORT_CODE: u16 = 0;
    const IMPORT_NAME: u16 = 1;
    let size = symbol.len() + 1 + dll.len() + 1;
    let mut out = Vec::with_capacity(20 + size);
    out.extend_from_slice(&0u16.to_le_bytes()); // IMAGE_FILE_MACHINE_UNKNOWN
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // version
    out.extend_from_slice(&machine.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // time stamp
    out.extend_from_slice(&count(size).to_le_bytes());
    out.extend_from_slice(&u16::try_from(hint).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(&(IMPORT_CODE | (IMPORT_NAME << 2)).to_le_bytes());
    out.extend_from_slice(symbol.as_bytes());
    out.push(0);
    out.extend_from_slice(dll.as_bytes());
    out.push(0);
    out
}

/// Appends an archive member: its 60-byte header, `data`, and a padding
/// byte to an even offset.
fn member(out: &mut Vec<u8>, name: &str, data: &[u8]) {
    let header = format!(
        "{name:<16}{date:<12}{uid:<6}{gid:<6}{mode:<8}{size:<10}`\n",
        date = 0,
        uid = "",
        gid = "",
        mode = 644,
        size = data.len()
    );
    debug_assert_eq!(header.len(), 60);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(b'\n');
    }
}

/// The bytes of `names`, each with its NUL.
fn names_size(names: &[(String, usize)]) -> usize {
    names.iter().map(|(name, _)| name.len() + 1).sum()
}

/// `len` rounded up to even: a member's room in the archive.
fn padded(len: usize) -> usize {
    len + len % 2
}

fn count(n: usize) -> u32 {
    u32::try_from(n).expect("an import library under 4 GiB")
}

/// A text stub (TAPI v4) for the dylib installed at `install_name`,
/// exporting `symbols` (as the object file spells them) to `target`, such
/// as `arm64-macos`.
#[must_use]
pub fn text_stub(install_name: &str, target: &str, symbols: &[String]) -> String {
    let mut text = format!(
        "--- !tapi-tbd\ntbd-version:     4\ntargets:         [ {target} ]\n\
         install-name:    '{install_name}'\nexports:\n  - targets:         [ {target} ]\n\
         \x20   symbols:         [ "
    );
    text.push_str(&symbols.join(", "));
    text.push_str(" ]\n...\n");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    /// Reads an archive back: each member's name and data.
    fn members(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        assert_eq!(&bytes[..8], b"!<arch>\n");
        let mut at = 8;
        let mut found = Vec::new();
        while at < bytes.len() {
            let header = std::str::from_utf8(&bytes[at..at + 60]).expect("an ASCII header");
            assert!(header.ends_with("`\n"), "{header:?}");
            let size: usize = header[48..58].trim().parse().expect("a size");
            let data = bytes[at + 60..at + 60 + size].to_vec();
            found.push((header[..16].trim_end().to_owned(), data));
            at = padded(at + 60 + size);
        }
        found
    }

    #[test]
    fn an_import_library_names_each_symbol_twice() {
        let bytes = import_library(
            "kernel32.dll",
            MACHINE_AMD64,
            &strings(&["ExitProcess", "WriteFile"]),
        );
        let found = members(&bytes);
        let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["/", "/", "kernel32.dll/", "kernel32.dll/"]);
        let first = &found[0].1;
        assert_eq!(u32::from_be_bytes(first[..4].try_into().unwrap()), 4);
        let offset = u32::from_be_bytes(first[4..8].try_into().unwrap()) as usize;
        let object = &bytes[offset + 60..];
        assert_eq!(&object[2..4], &[0xFF, 0xFF]);
        assert_eq!(u16::from_le_bytes([object[6], object[7]]), MACHINE_AMD64);
        assert!(object[20..].starts_with(b"ExitProcess\0kernel32.dll\0"));
        let second = &found[1].1;
        let tail = String::from_utf8_lossy(&second[4 + 8 + 4 + 8..]);
        assert_eq!(
            tail.split('\0').collect::<Vec<_>>(),
            [
                "ExitProcess",
                "WriteFile",
                "__imp_ExitProcess",
                "__imp_WriteFile",
                ""
            ]
        );
    }

    #[test]
    fn a_long_dll_name_goes_in_the_long_names() {
        let bytes = import_library(
            "api-ms-win-core-synch-l1-2-0.dll",
            MACHINE_ARM64,
            &strings(&["WaitOnAddress"]),
        );
        let found = members(&bytes);
        assert_eq!(
            found[2],
            (
                "//".to_owned(),
                b"api-ms-win-core-synch-l1-2-0.dll/\n".to_vec()
            )
        );
        assert_eq!(found[3].0, "/0");
    }

    #[test]
    fn a_text_stub_lists_its_symbols() {
        let text = text_stub(
            "/usr/lib/libSystem.B.dylib",
            "arm64-macos",
            &strings(&["_write", "dyld_stub_binder"]),
        );
        assert_eq!(
            text,
            "--- !tapi-tbd\ntbd-version:     4\ntargets:         [ arm64-macos ]\n\
             install-name:    '/usr/lib/libSystem.B.dylib'\nexports:\n  \
             - targets:         [ arm64-macos ]\n    symbols:         [ _write, dyld_stub_binder ]\n...\n"
        );
    }

    #[test]
    fn stubs_join_the_runtime_and_the_program() {
        let dir = std::env::temp_dir().join(format!("lilac-stubs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let target = Target::parse("aarch64-apple-darwin").expect("a target");
        let info = target.link_info().expect("links");
        let imports = [SystemImport {
            library: lilac_driver::LIB_SYSTEM.to_owned(),
            kind: ImportKind::Dylib,
            symbols: strings(&["memcpy", "write"]),
        }];
        let paths = write(&imports, &info, target, &dir).expect("writes");
        assert_eq!(paths, [dir.join("libSystem.B.tbd")]);
        let text = std::fs::read_to_string(&paths[0]).expect("reads");
        assert!(
            text.contains("[ ___chkstk_darwin, __tlv_bootstrap, _bzero, _memcmp, _memcpy, _memmove, _memset, _write, dyld_stub_binder ]"),
            "{text}"
        );
        let windows = Target::parse("x86_64-pc-windows-msvc").expect("a target");
        let none = write(&[], &windows.link_info().expect("links"), windows, &dir).expect("writes");
        assert!(none.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
