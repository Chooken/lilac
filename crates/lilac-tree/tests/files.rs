//! All of a file is in its tree, whatever is in the file.
//!
//! `LILAC_SEED=<number>` makes up other broken code, and `LILAC_ROUNDS=<number>` as many times as much.

use std::path::{Path, PathBuf};

use lilac_tree::{Loose, NodeKind, Part, PieceKind, Tree};

/// Every file of code in the repository, and in the folders that `LILAC_TREE_FOLDERS`
/// names, with a `;` between them.
fn files() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let own = [
        "lib",
        "libraries",
        "examples",
        "tests",
        "templates",
        "bench",
    ];
    let mut folders: Vec<PathBuf> = own.iter().map(|name| root.join(name)).collect();
    if let Ok(more) = std::env::var("LILAC_TREE_FOLDERS") {
        folders.extend(more.split(';').map(PathBuf::from));
    }

    let mut files = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "build") {
                    folders.push(path);
                }
            } else if path.extension().is_some_and(|end| end == "lilac") {
                let text = std::fs::read_to_string(&path).expect("a text");
                files.push((path, text));
            }
        }
    }
    assert!(files.len() > 500, "{} files", files.len());
    // Each system lists them in an order of its own.
    files.sort();
    files
}

/// The text of `node`: what is right in it, its children, and the white space between.
/// `end` is where the text written until now ends.
fn write(text: &str, tree: &Tree, node: usize, out: &mut String, end: &mut usize) {
    let own = tree.nodes[node];
    let mut at = own.first as usize;
    let add = |piece: usize, out: &mut String, end: &mut usize| {
        let piece = tree.pieces[piece];
        let gap = &text[*end..piece.start as usize];
        let space = |letter: char| letter.is_ascii_whitespace() || letter == '\u{FEFF}';
        assert!(gap.chars().all(space), "{gap:?} is in no piece");
        out.push_str(gap);
        out.push_str(&text[piece.start as usize..piece.end as usize]);
        *end = piece.end as usize;
    };
    for child in tree.children(node) {
        let inside = tree.nodes[child];
        assert_eq!(inside.parent as usize, node);
        assert!(own.first <= inside.first && inside.first < inside.end && inside.end <= own.end);
        assert!(at <= inside.first as usize, "two children have one piece");
        while at < inside.first as usize {
            add(at, out, end);
            at += 1;
        }
        write(text, tree, child, out, end);
        at = inside.end as usize;
    }
    while at < own.end as usize {
        add(at, out, end);
        at += 1;
    }
}

fn comes_back(text: &str, tree: &Tree) -> bool {
    let (mut out, mut end) = (String::new(), 0);
    write(text, tree, 0, &mut out, &mut end);
    let rest = &text[end..];
    assert!(
        rest.trim_start_matches('\u{FEFF}').trim().is_empty(),
        "{rest:?} is missing"
    );
    out.push_str(rest);
    out == text
}

#[test]
fn every_file_comes_back_byte_for_byte() {
    let mut bytes = 0;
    for (path, text) in files() {
        let tree = Tree::read(&text);
        assert!(comes_back(&text, &tree), "{}", path.display());
        bytes += text.len();
        let has_errors = tree.nodes.iter().any(|node| node.kind == NodeKind::Error)
            || tree
                .pieces
                .iter()
                .any(|piece| piece.kind == PieceKind::Unknown);
        let name = path.to_string_lossy().to_lowercase();
        let is_wrong = name.contains("fails_") || name.contains("recovers_");
        assert!(!has_errors || is_wrong, "{}", path.display());
    }
    println!("{bytes} bytes");
}

/// What `LILAC_SEED` and `LILAC_ROUNDS` say: other made-up code than usual, and how many times as much.
fn asked(name: &str, otherwise: u64) -> u64 {
    std::env::var(name).map_or(otherwise, |text| text.parse().expect("a number"))
}

/// Numbers that look like chance and are the same each time.
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % end as u64).expect("it is below a usize")
    }
}

/// Files with pieces taken out, put in and moved, as they are while somebody types.
#[test]
fn broken_code_comes_back_too() {
    let signs = [
        "{",
        "}",
        "(",
        ")",
        "[",
        "]",
        "\"",
        "$\"",
        "'",
        "\\",
        "=>",
        "->",
        ".",
        ",",
        "if",
        "match",
        "else",
        "function",
        "é",
        "\u{1F9C7}",
        "\r\n",
        "// ",
        "///",
        "@",
        "#",
    ];
    // Git chooses the line ends for each system.
    let files = files().into_iter();
    let files: Vec<String> = files.map(|(_, text)| text.replace("\r\n", "\n")).collect();
    let seed = asked("LILAC_SEED", 0);
    let count = usize::try_from(3000 * asked("LILAC_ROUNDS", 1)).expect("small");
    let broken = |at: usize| {
        let own = (seed << 32 | at as u64) + 1;
        let mut random = Random(own.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let text = &files[random.below(files.len())];
        let mut letters: Vec<char> = text.chars().take(6000).collect();
        for _ in 0..=random.below(6) {
            if letters.is_empty() {
                break;
            }
            let at = random.below(letters.len());
            let end = (at + random.below(40)).min(letters.len());
            match random.below(3) {
                0 => drop(letters.drain(at..end)),
                1 => {
                    let sign = signs[random.below(signs.len())];
                    letters.splice(at..at, sign.chars());
                }
                _ => {
                    let moved: Vec<char> = letters.drain(at..end).collect();
                    let to = random.below(letters.len() + 1);
                    letters.splice(to..to, moved);
                }
            }
        }
        let text: String = letters.into_iter().collect();
        if random.below(2) == 0 {
            text
        } else {
            text.replace('\n', "\r\n")
        }
    };
    let wrong = lilac_span::parallel::each(
        count,
        || (),
        |(), at| {
            let text = broken(at);
            let read = std::panic::catch_unwind(|| {
                [
                    Tree::read(&text),
                    Tree::read_loose(&text, Loose::Statements),
                    Tree::read_loose(&text, Loose::Values),
                ]
                .iter()
                .all(|tree| comes_back(&text, tree))
            });
            (!read.unwrap_or(false)).then_some(text)
        },
    );
    let wrong: Vec<String> = wrong.into_iter().flatten().collect();
    if let Some(first) = wrong.iter().min_by_key(|text| text.len()) {
        panic!("{} of {count} fail, the shortest:\n{first}", wrong.len());
    }
}

#[test]
fn loose_code_is_what_it_is_read_as() {
    let kinds = |text: &str, loose: Loose| -> Vec<NodeKind> {
        let tree = Tree::read_loose(text, loose);
        assert!(comes_back(text, &tree));
        tree.children(0)
            .map(|child| tree.nodes[child].kind)
            .collect()
    };
    let values = "a + 1, // One\n .Red, n as Int";
    assert_eq!(
        kinds(values, Loose::Values),
        [NodeKind::Binary, NodeKind::Tag, NodeKind::Cast]
    );
    assert_eq!(
        kinds("n: Int = 1\nstop()\nif a { }", Loose::Statements),
        [NodeKind::Variable, NodeKind::Call, NodeKind::If]
    );
    // What comes after a value and is none is in the tree, and in no value.
    assert_eq!(kinds("a } b", Loose::Values)[0], NodeKind::Name);
    assert_eq!(kinds("", Loose::Values), []);
}

/// The Lilac library has the same kinds, in the same order: they come to it as numbers.
#[test]
fn the_lilac_library_has_the_same_kinds() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../libraries/Lilac/node_kind.lilac");
    let text = std::fs::read_to_string(path).expect("a text");
    let tree = Tree::read(&text);
    let mut found: Vec<Vec<&str>> = Vec::new();
    for (at, node) in tree.nodes.iter().enumerate() {
        match node.kind {
            NodeKind::Either => found.push(Vec::new()),
            NodeKind::Variant => {
                let (start, end) = tree.place(at);
                let name = text[start..end].lines().last().expect("a name");
                found.last_mut().expect("an either").push(name.trim());
            }
            _ => {}
        }
    }
    let kinds: Vec<&str> = NodeKind::ALL.iter().map(|(_, name)| *name).collect();
    let parts: Vec<&str> = Part::ALL.iter().map(|(_, name)| *name).collect();
    let pieces: Vec<&str> = PieceKind::ALL.iter().map(|(_, name)| *name).collect();
    assert_eq!(found, [kinds, parts, pieces]);
}
