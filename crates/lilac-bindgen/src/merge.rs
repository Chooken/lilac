//! Merging each target's declarations into one file: an item the same on
//! every target is written once, and one that differs, or exists only on
//! some, goes under a top-level `if @builtin.Target.os == …` (or, for the
//! C layout test, `#if defined(…)`).

use lilac_target::{Arch, Os, Target};

/// One declaration of a file, as a target wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// What names it in every target's output (its Lilac name).
    pub key: String,
    /// The declaration, docs included, without a final newline.
    pub text: String,
}

/// The language the conditions are written in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    /// A top-level `if` over items.
    Lilac,
    /// The preprocessor's `#if`.
    C,
}

/// The variants of one key: each distinct text and the targets writing
/// it, ordered by first target.
type Variants<'a> = Vec<(Vec<usize>, &'a str)>;

/// What the merged file is made of.
enum Piece<'a> {
    /// The same on every target.
    Plain(&'a str),
    /// A conditional block: its arms' target sets, and per arm each key's
    /// text.
    Block(Vec<Vec<usize>>, Vec<Vec<&'a str>>),
}

/// Merges `per_target` (one list of units per target of `targets`, in
/// each target's order) into one text.
pub fn merge(targets: &[Target], per_target: &[Vec<Unit>], syntax: Syntax) -> String {
    let keys = ordered_keys(per_target);
    let mut pieces: Vec<Piece> = Vec::new();
    for key in &keys {
        let variants = variants(per_target, key);
        if let [(all, text)] = variants.as_slice() {
            if all.len() == targets.len() {
                pieces.push(Piece::Plain(text));
                continue;
            }
        }
        let sets: Vec<Vec<usize>> = variants.iter().map(|(set, _)| set.clone()).collect();
        if let Some(Piece::Block(previous, arms)) = pieces.last_mut() {
            if *previous == sets {
                for (arm, (_, text)) in arms.iter_mut().zip(&variants) {
                    arm.push(text);
                }
                continue;
            }
        }
        let arms = variants.iter().map(|(_, text)| vec![*text]).collect();
        pieces.push(Piece::Block(sets, arms));
    }
    let texts: Vec<String> = pieces
        .iter()
        .map(|piece| match piece {
            Piece::Plain(text) => (*text).to_owned(),
            Piece::Block(sets, arms) => block(targets, sets, arms, syntax),
        })
        .collect();
    join_units(texts.iter().map(String::as_str))
}

/// Every key, in the first target's order, each later target's new keys
/// after the key they follow there.
fn ordered_keys(per_target: &[Vec<Unit>]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for units in per_target {
        let mut after: Option<usize> = None;
        for unit in units {
            if let Some(at) = keys.iter().position(|key| *key == unit.key) {
                after = Some(at);
            } else {
                let at = after.map_or(0, |at| at + 1);
                keys.insert(at, unit.key.clone());
                after = Some(at);
            }
        }
    }
    keys
}

fn variants<'a>(per_target: &'a [Vec<Unit>], key: &str) -> Variants<'a> {
    let mut variants: Variants = Vec::new();
    for (target, units) in per_target.iter().enumerate() {
        let Some(unit) = units.iter().find(|unit| unit.key == key) else {
            continue;
        };
        match variants.iter_mut().find(|(_, text)| *text == unit.text) {
            Some((set, _)) => set.push(target),
            None => variants.push((vec![target], &unit.text)),
        }
    }
    variants
}

/// One conditional block. When every target has the item, the arm with
/// the most targets is the `else`.
fn block(targets: &[Target], sets: &[Vec<usize>], arms: &[Vec<&str>], syntax: Syntax) -> String {
    let covered: usize = sets.iter().map(Vec::len).sum();
    let mut order: Vec<usize> = (0..sets.len()).collect();
    let fallback = (covered == targets.len())
        .then(|| (0..sets.len()).max_by_key(|&arm| sets[arm].len()))
        .flatten();
    if let Some(fallback) = fallback {
        order.retain(|&arm| arm != fallback);
        order.push(fallback);
    }
    let mut out = String::new();
    for (index, &arm) in order.iter().enumerate() {
        let body = join_units(arms[arm].iter().copied());
        let is_else = Some(arm) == fallback;
        let condition = condition(targets, &sets[arm], syntax);
        match syntax {
            Syntax::Lilac => {
                let head = match (index, is_else) {
                    (0, _) => format!("if {condition} {{\n"),
                    (_, true) => "} else {\n".to_owned(),
                    _ => format!("}} else if {condition} {{\n"),
                };
                out.push_str(&head);
                out.push_str(&indent(&body));
                out.push('\n');
            }
            Syntax::C => {
                let head = match (index, is_else) {
                    (0, _) => format!("#if {condition}\n"),
                    (_, true) => "#else\n".to_owned(),
                    _ => format!("#elif {condition}\n"),
                };
                out.push_str(&head);
                out.push_str(&body);
                out.push('\n');
            }
        }
    }
    out.push_str(match syntax {
        Syntax::Lilac => "}",
        Syntax::C => "#endif",
    });
    out
}

/// The condition true on exactly the targets `set` names: a whole system
/// where `set` has every configured target of it, else each target's
/// system and architecture.
fn condition(targets: &[Target], set: &[usize], syntax: Syntax) -> String {
    let mut systems: Vec<Os> = Vec::new();
    for &target in set {
        if !systems.contains(&targets[target].os) {
            systems.push(targets[target].os);
        }
    }
    let mut atoms: Vec<(String, bool)> = Vec::new();
    for os in systems {
        let all = targets
            .iter()
            .enumerate()
            .filter(|(_, target)| target.os == os)
            .all(|(index, _)| set.contains(&index));
        if all {
            atoms.push((os_test(os, syntax), false));
        } else {
            for &target in set.iter().filter(|&&target| targets[target].os == os) {
                let arch = arch_test(targets[target].arch, syntax);
                let both = match syntax {
                    Syntax::Lilac => format!("{} and {arch}", os_test(os, syntax)),
                    Syntax::C => format!("{} && {arch}", os_test(os, syntax)),
                };
                atoms.push((both, true));
            }
        }
    }
    let alone = atoms.len() == 1;
    let atoms: Vec<String> = atoms
        .into_iter()
        .map(|(atom, compound)| {
            if compound && !alone {
                format!("({atom})")
            } else {
                atom
            }
        })
        .collect();
    atoms.join(match syntax {
        Syntax::Lilac => " or ",
        Syntax::C => " || ",
    })
}

fn os_test(os: Os, syntax: Syntax) -> String {
    match syntax {
        Syntax::Lilac => format!("@builtin.Target.os == .{}", os.builtin_name()),
        Syntax::C => match os {
            Os::Windows => "defined(_WIN32)",
            // Both define `__APPLE__`; Clang's deployment-target macro
            // tells them apart.
            Os::Macos => "defined(__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__)",
            Os::Ios => "defined(__ENVIRONMENT_IPHONE_OS_VERSION_MIN_REQUIRED__)",
            _ => "defined(__linux__)",
        }
        .to_owned(),
    }
}

fn arch_test(arch: Arch, syntax: Syntax) -> String {
    match syntax {
        Syntax::Lilac => format!("@builtin.Target.arch == .{}", arch.builtin_name()),
        Syntax::C => match arch {
            Arch::X86 => "defined(__i386__)",
            Arch::X86_64 => "defined(__x86_64__)",
            Arch::Arm => "defined(__arm__)",
            Arch::Aarch64 => "defined(__aarch64__)",
            Arch::Riscv32 => "(defined(__riscv) && __riscv_xlen == 32)",
            Arch::Riscv64 => "(defined(__riscv) && __riscv_xlen == 64)",
            Arch::Wasm32 => "defined(__wasm32__)",
            Arch::Wasm64 => "defined(__wasm64__)",
        }
        .to_owned(),
    }
}

/// `text` indented four spaces, blank lines left empty.
fn indent(text: &str) -> String {
    text.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("    {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Declarations joined by a blank line, except two one-line declarations
/// with no docs, which sit on consecutive lines.
pub fn join_units<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    let compact = |text: &str| !text.contains('\n') && !text.starts_with("///");
    let mut out = String::new();
    let mut previous: Option<&str> = None;
    for text in texts {
        if let Some(previous) = previous {
            out.push_str(if compact(previous) && compact(text) {
                "\n"
            } else {
                "\n\n"
            });
        }
        out.push_str(text);
        previous = Some(text);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{merge, Syntax, Unit};
    use lilac_target::Target;

    fn unit(key: &str, text: &str) -> Unit {
        Unit {
            key: key.to_owned(),
            text: text.to_owned(),
        }
    }

    fn targets(triples: &[&str]) -> Vec<Target> {
        triples
            .iter()
            .map(|triple| Target::parse(triple).expect("a target"))
            .collect()
    }

    #[test]
    fn differing_items_go_under_conditions() {
        let targets = targets(&[
            "x86_64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
        ]);
        let per_target = vec![
            vec![
                unit("A", "A: alias CInt"),
                unit("B", "B: alias Uint16"),
                unit("C", "C: alias CLong"),
            ],
            vec![
                unit("A", "A: alias CInt"),
                unit("B", "B: alias Int32"),
                unit("C", "C: alias CLong2"),
            ],
            vec![
                unit("A", "A: alias CInt"),
                unit("B", "B: alias Uint32"),
                unit("C", "C: alias CLong2"),
            ],
        ];
        assert_eq!(
            merge(&targets, &per_target, Syntax::Lilac),
            "A: alias CInt

if @builtin.Target.os == .Windows {
    B: alias Uint16
} else if @builtin.Target.os == .Linux and @builtin.Target.arch == .X86_64 {
    B: alias Int32
} else {
    B: alias Uint32
}

if @builtin.Target.os == .Windows {
    C: alias CLong
} else {
    C: alias CLong2
}"
        );
    }

    #[test]
    fn items_on_some_targets_have_no_else_and_share_a_block() {
        let targets = targets(&[
            "x86_64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
            "aarch64-apple-darwin",
        ]);
        let per_target = vec![
            vec![
                unit("A", "A: alias CInt"),
                unit("W", "W: alias CInt"),
                unit("X", "X: alias CInt"),
            ],
            vec![unit("A", "A: alias CInt")],
            vec![
                unit("A", "A: alias CInt"),
                unit("W", "W: alias CInt"),
                unit("X", "X: alias CInt"),
            ],
        ];
        assert_eq!(
            merge(&targets, &per_target, Syntax::Lilac),
            "A: alias CInt

if @builtin.Target.os == .Windows or @builtin.Target.os == .MacOs {
    W: alias CInt
    X: alias CInt
}"
        );
        assert_eq!(
            merge(&targets, &per_target, Syntax::C),
            "A: alias CInt

#if defined(_WIN32) || defined(__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__)
W: alias CInt
X: alias CInt
#endif"
        );
    }

    #[test]
    fn later_targets_keys_follow_their_predecessor() {
        let targets = targets(&["x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"]);
        let per_target = vec![
            vec![unit("A", "A: alias CInt"), unit("C", "C: alias CInt")],
            vec![
                unit("A", "A: alias CInt"),
                unit("B", "B: alias CInt"),
                unit("C", "C: alias CInt"),
            ],
        ];
        assert_eq!(
            merge(&targets, &per_target, Syntax::Lilac),
            "A: alias CInt

if @builtin.Target.os == .Linux {
    B: alias CInt
}

C: alias CInt"
        );
    }
}
