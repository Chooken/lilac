# Files and folders

> Status: done (2026-12-24). The scope is `docs/roadmap-done.md` 14.1. `docs/io-plan.md` covers
> reading and writing a file, and left this out.

## What a program can do

All of it is in `Standard.Io`, beside `read_file` and `remove_file`. A path is a
`Format`, `/` works on every system, and a failure is an `Io.Error`.

| Function | What it does |
|---|---|
| `list_folder(path) List[FolderEntry]` | what is in the folder, in order of name |
| `create_folder(path)` | makes the folder, and any it is in that are missing. One already there is fine |
| `remove_folder(path)` | removes an empty folder |
| `rename(from, to)` | renames or moves a file or folder. A file at `to` is replaced |
| `path_info(path) PathInfo` | what is there: its kind, size and times |
| `exists(path) Bool` | whether anything is there |

```lilac
FolderEntry: structure {
    name: String
    kind: PathKind
}

PathInfo: structure {
    kind: PathKind
    size: Uint64
    modified: Int64
    created: Optional[Int64]
}

PathKind: either { File, Folder, Link, Other }
```

Times are nanoseconds since 1970 began, in UTC, as `Os.wall_clock_nanos` and
SDL count them.

## Decisions

- **"Folder", not "directory".** It is the word the language already uses for a
  namespace's home, and the one people see on their screen. `Os.Error` keeps
  `IsDirectory` and the like: renaming them gains nothing.
- **A listing is sorted.** Windows gives names in order and Linux in the order
  of a hash table, so a program that forgot to sort would work on one and not
  the other.
- **A listing gives names, not paths.** `$"{folder}/{entry.name}"` is the path.
  `.` and `..` are left out.
- **A name that is not valid text** (Linux allows any bytes, Windows half a
  UTF-16 pair) shows U+FFFD for what is broken. One odd file must not make a
  whole folder unreadable. Such a file cannot be opened by the name shown.
- **`path_info` follows a link**, as opening the path would. A listing doesn't:
  it says `.Link`, so walking a tree does not go round in circles. On Windows
  only symbolic links and junctions are links, not every reparse point:
  OneDrive marks ordinary files with one.
- **No access time.** Most systems no longer keep it up to date.
- **`created` may be missing**, as some Linux file systems don't keep it.

## Left out

- **Removing a folder with everything in it.** Done by path, another program
  can swap a folder for a link between the look and the removal, and the
  removal then follows it somewhere else (Rust fixed this as
  CVE-2022-21658). It needs calls relative to an open folder on each system.
  Worth doing when something needs it.
- Watching for changes, permissions, making links, temporary files, and a
  `Path` type.

## How it is built

`Os` gets the portable calls over what each system has:

| `Os` | Windows | Linux | macOS |
|---|---|---|---|
| `open_folder`, `next_entry`, `close_folder` | `FindFirstFileW` and the rest | `getdents64` | `opendir`, `readdir` |
| `path_info` | `CreateFileW`, `GetFileInformationByHandle` | `statx` | `stat` |
| `create_folder`, `remove_folder`, `rename` | `CreateDirectoryW`, `RemoveDirectoryW`, `MoveFileExW` | `mkdirat`, `unlinkat`, `renameat2` | `mkdir`, `rmdir`, `rename` |

- On an Intel Mac, `stat` and `readdir` with 64-bit file numbers have names of
  their own (`stat$INODE64`).
- An empty path is `.NotFound` everywhere. On Windows, adding the `\*` that a
  listing needs would otherwise list the whole drive.

## Tests

`tests/standard`'s `Io.folders` works in a folder of its own: it makes one
inside another that is missing, lists it (order, kinds, a name that is not
ASCII), renames, replaces a file, and checks each failure: a missing path, a
folder that is not empty, a file where a folder should be. The raw structures'
sizes are checked against C's. `crates/lilac-cli/tests/sync_link.rs` builds it
for every native target.
