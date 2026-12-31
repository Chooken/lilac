//! A mistake costs what it is in, and nothing else: each file of code here gets one mistake after the
//! other, and all that stands before and behind it has to be in the tree as it was.
//!
//! It takes every third file. `LILAC_MISTAKES=<file>` takes all, and writes what each mistake cost, to compare
//! two parsers.
//!
//! `LILAC_SEED=<number>` makes other mistakes, and `LILAC_ROUNDS=<number>` as many times as many.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use lilac_ast::{NodeKind, ParsedNode, Part};
use lilac_error::Diags;
use lilac_lex::{Lexer, Token, TokenKind};
use lilac_parse::Parser;
use lilac_span::FileId;

fn files() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let own = ["lib", "libraries", "examples", "tests", "bench"];
    let mut folders: Vec<PathBuf> = own.iter().map(|name| root.join(name)).collect();
    let mut files = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "build") {
                    folders.push(path);
                }
            } else if path.extension().is_some_and(|end| end == "lilac") {
                // Git chooses the line ends for each system, and the lengths are the seeds.
                let text = std::fs::read_to_string(&path).expect("reads");
                files.push((path, text.replace("\r\n", "\n")));
            }
        }
    }
    files.sort();
    files
}

/// A file as the parser reads it.
struct Read {
    tokens: Vec<Token>,
    nodes: Vec<ParsedNode>,
    errors: usize,
    /// The first byte of each thing that the parser reported.
    reported: Vec<usize>,
}

fn read(text: &str) -> Read {
    let (tokens, errors) = Lexer::lex_all(text, FileId(0));
    let mut diags = Diags::new();
    let mut parser = Parser::new(tokens.clone(), FileId(0)).with_nodes();
    let program = parser.parse_program(&mut diags);
    Read {
        tokens,
        nodes: program.nodes,
        errors: errors.len() + diags.diagnostics().len(),
        reported: diags
            .diagnostics()
            .iter()
            .filter_map(|error| error.labels.iter().find(|label| label.primary))
            .map(|label| label.span.lo.0 as usize)
            .collect(),
    }
}

impl Read {
    /// Where the node is in the text.
    fn place(&self, node: &ParsedNode) -> (usize, usize) {
        let first = self.tokens[node.first as usize].span;
        let last = self.tokens[node.end as usize - 1].span;
        (first.lo.0 as usize, last.hi.0 as usize)
    }
}

/// How many reports marked nothing in the smallest thing that was being read there. No node of a file
/// without any may have a mark.
fn marked_elsewhere(read: &Read) -> usize {
    let marked: Vec<_> = read.nodes.iter().filter(|node| node.has_mistake).collect();
    assert_eq!(marked.is_empty(), read.reported.is_empty());
    assert!(marked.len() <= read.reported.len());
    let is_elsewhere = |place: &&usize| {
        let at = read
            .tokens
            .partition_point(|token| (token.span.lo.0 as usize) < **place);
        let at = u32::try_from(at).expect("small");
        // Something of it before the place and something behind it: so it wasn't done.
        let around = |node: &&ParsedNode| node.first < at && at + 1 < node.end;
        let around = read.nodes.iter().filter(around);
        let smallest = around.min_by_key(|node| node.end - node.first);
        let (first, end) = smallest.map_or((0, u32::MAX), |node| (node.first, node.end));
        !marked.iter().any(|node| {
            let is_in = node.first >= first && node.end <= end;
            // What isn't finished on its line mostly shows itself on a later one.
            let is_before = node.end < at && read.tokens[node.end as usize].newline_before;
            is_before || (is_in && node.first <= at && at <= node.end)
        })
    };
    read.reported.iter().filter(is_elsewhere).count()
}

/// What stands by itself: a declaration, a statement, an arm.
fn stands_alone(kind: NodeKind) -> bool {
    use NodeKind::{
        Alias, Arm, Assign, Break, Call, Constant, Continue, Either, Fail, Field, Function, Global,
        Guard, If, Loop, Match, Private, Return, Structure, Test, Using, Variable, Variant,
    };
    matches!(
        kind,
        Using
            | Private
            | Test
            | Function
            | Structure
            | Either
            | Alias
            | Constant
            | Global
            | Field
            | Variant
            | Arm
            | Variable
            | Assign
            | If
            | Loop
            | Match
            | Guard
            | Return
            | Fail
            | Break
            | Continue
            | Call
    )
}

/// The bytes from `start` to `end` become `text`.
struct Mistake {
    name: &'static str,
    start: usize,
    end: usize,
    text: &'static str,
}

/// What `LILAC_SEED` and `LILAC_ROUNDS` say: other made-up code than usual, and how many times as much.
fn asked(name: &str, otherwise: u64) -> u64 {
    std::env::var(name).map_or(otherwise, |text| text.parse().expect("a number"))
}

/// Which numbers `text` gets in each round.
fn seeds(text: &str) -> impl Iterator<Item = u64> {
    let first = asked("LILAC_SEED", 0);
    let length = text.len() as u64;
    (first..first + asked("LILAC_ROUNDS", 1)).map(move |seed| length + (seed << 32))
}

/// Numbers that are the same each time.
struct Random(u64);

impl Random {
    fn below(&mut self, most: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(0x5851_F42D_4C95_7F2D)
            .wrapping_add(0x1405_7B7E_F767_814F);
        usize::try_from((self.0 >> 33) % most.max(1) as u64).expect("small")
    }
}

/// Some mistakes that somebody makes while typing.
#[allow(clippy::too_many_lines)] // Most of it is lists.
fn mistakes(text: &str, whole: &Read, random: &mut Random) -> Vec<Mistake> {
    let mut made = Vec::new();
    let place = |token: &Token| (token.span.lo.0 as usize, token.span.hi.0 as usize);
    let gone = [
        ("no {", TokenKind::LBrace),
        ("no }", TokenKind::RBrace),
        ("no (", TokenKind::LParen),
        ("no )", TokenKind::RParen),
        ("no =>", TokenKind::FatArrow),
        ("no ->", TokenKind::Arrow),
        ("no :", TokenKind::Colon),
        ("no =", TokenKind::Eq),
        ("no name", TokenKind::Ident),
        ("no if", TokenKind::KwIf),
        ("no else", TokenKind::KwElse),
        ("no .", TokenKind::Dot),
    ];
    for (name, kind) in gone {
        let all: Vec<_> = whole
            .tokens
            .iter()
            .filter(|token| token.kind == kind)
            .collect();
        for _ in 0..2 {
            if let Some(token) = all.get(random.below(all.len())) {
                let (start, end) = place(token);
                made.push(Mistake {
                    name,
                    start,
                    end,
                    text: "",
                });
            }
        }
    }
    let more = [
        "{", "}", "(", ")", "->", "=>", ",", ".", "if", "x", "=", ":",
    ];
    let names = [
        "one { more",
        "one } more",
        "one ( more",
        "one ) more",
        "one -> more",
        "one => more",
        "one , more",
        "one . more",
        "one if more",
        "one name more",
        "one = more",
        "one : more",
    ];
    for (name, more) in names.into_iter().zip(more) {
        let token = &whole.tokens[random.below(whole.tokens.len())];
        let start = place(token).0;
        let text = match more {
            "if" => " if ",
            "x" => " x ",
            _ => more,
        };
        made.push(Mistake {
            name,
            start,
            end: start,
            text,
        });
    }
    let parts = |part: Part, kind: Option<NodeKind>| -> Vec<(usize, usize)> {
        let nodes = whole.nodes.iter();
        nodes
            .filter(|node| node.part == part && kind.is_none_or(|kind| node.kind == kind))
            .map(|node| whole.place(node))
            .collect()
    };
    let conditions = parts(Part::Condition, None);
    let patterns = parts(Part::Pattern, None);
    // Behind an arm that ends in a value `-2` goes on with it, whatever line it is on. Only its `=>` says otherwise.
    let mut plain_patterns = patterns.clone();
    plain_patterns.retain(|(start, _)| !text[*start..].starts_with('-'));
    for (name, places, only_behind, text) in [
        ("no condition", &conditions, false, ""),
        ("half a condition", &conditions, true, " > "),
        ("no pattern", &patterns, false, ""),
        ("two patterns", &plain_patterns, true, ", 2"),
        ("two captures", &plain_patterns, true, " -> a: Int, b: Int"),
        ("a capture that is none", &plain_patterns, true, " -> 2"),
    ] {
        for _ in 0..2 {
            if let Some((start, end)) = places.get(random.below(places.len())) {
                let start = if only_behind { *end } else { *start };
                made.push(Mistake {
                    name,
                    start,
                    end: *end,
                    text,
                });
            }
        }
    }
    // The rest of a line isn't there yet.
    for _ in 0..4 {
        let start = place(&whole.tokens[random.below(whole.tokens.len())]).0;
        let end = text[start..]
            .find('\n')
            .map_or(text.len(), |end| start + end);
        let end = if text[..end].ends_with('\r') {
            end - 1
        } else {
            end
        };
        made.push(Mistake {
            name: "half a line",
            start,
            end: end.max(start),
            text: "",
        });
    }
    made
}

/// What a mistake cost.
struct Cost {
    errors: usize,
    /// See [`marked_elsewhere`].
    elsewhere: usize,
    /// Whether there are as many `{` as `}`, and never more of the second.
    is_balanced: bool,
    /// What stands before or behind it and isn't in the tree.
    lost: usize,
    /// What it is in, and isn't there any more.
    around: usize,
}

fn cost(text: &str, whole: &Read, mistake: &Mistake) -> Cost {
    let changed = [&text[..mistake.start], mistake.text, &text[mistake.end..]].concat();
    let broken = read(&changed);
    let there: HashSet<_> = broken
        .nodes
        .iter()
        .map(|node| (node.kind, broken.place(node)))
        .collect();
    let begun: HashSet<_> = there.iter().map(|(kind, place)| (*kind, place.0)).collect();
    let moved = |at: usize| at - (mistake.end - mistake.start) + mistake.text.len();
    let mut depth = 0i64;
    let mut is_balanced = true;
    for token in &broken.tokens {
        depth += i64::from(token.kind == TokenKind::LBrace);
        depth -= i64::from(token.kind == TokenKind::RBrace);
        is_balanced &= depth >= 0;
    }
    let mut cost = Cost {
        errors: broken.errors,
        elsewhere: marked_elsewhere(&broken),
        is_balanced: is_balanced && depth == 0,
        lost: 0,
        around: 0,
    };
    for node in whole.nodes.iter().filter(|node| stands_alone(node.kind)) {
        let (start, end) = whole.place(node);
        if end < mistake.start {
            cost.lost += usize::from(!there.contains(&(node.kind, (start, end))));
        } else if start > mistake.end {
            cost.lost += usize::from(!there.contains(&(node.kind, (moved(start), moved(end)))));
        } else if start < mistake.start && end > mistake.end {
            cost.around += usize::from(!begun.contains(&(node.kind, start)));
        }
    }
    cost
}

#[test]
fn a_mistake_costs_only_what_it_is_in() {
    let mut all: BTreeMap<&str, [usize; 6]> = BTreeMap::new();
    let mut lines = String::new();
    // All files take twenty seconds, so that is for who compares.
    let every = if std::env::var("LILAC_MISTAKES").is_ok() {
        1
    } else {
        3
    };
    for (path, text) in files().into_iter().step_by(every) {
        let whole = read(&text);
        assert!(whole.errors > 0 || marked_elsewhere(&whole) == 0);
        if whole.errors > 0 || whole.tokens.len() < 20 {
            continue;
        }
        let made = seeds(&text).flat_map(|seed| mistakes(&text, &whole, &mut Random(seed)));
        for mistake in made {
            let cost = cost(&text, &whole, &mistake);
            assert!(
                cost.errors > 0 || cost.is_balanced,
                "a missing brace went unsaid: {} at {} of {}",
                mistake.name,
                mistake.start,
                path.display()
            );
            let sum = all.entry(mistake.name).or_default();
            assert_eq!(
                cost.elsewhere,
                0,
                "no node has the mistake: {} at {} of {}",
                mistake.name,
                mistake.start,
                path.display()
            );
            sum[0] += 1;
            sum[1] += cost.errors;
            sum[2] += usize::from(cost.errors > 1);
            sum[3] += cost.lost;
            sum[4] += usize::from(cost.lost > 0);
            sum[5] += cost.around;
            let _ = writeln!(
                lines,
                "{}|{}|{}|{}|{}|{}",
                path.display(),
                mistake.start,
                mistake.name,
                cost.errors,
                cost.lost,
                cost.around
            );
        }
    }
    println!(
        "{:24} {:>7} {:>7} {:>7} {:>8} {:>7} {:>7}",
        "", "made", "errors", "several", "lost", "losing", "around"
    );
    let mut whole = [0; 6];
    for (name, sum) in &all {
        println!(
            "{name:24} {:7} {:7} {:7} {:8} {:7} {:7}",
            sum[0], sum[1], sum[2], sum[3], sum[4], sum[5]
        );
        for (all, one) in whole.iter_mut().zip(sum) {
            *all += one;
        }
    }
    println!(
        "{:24} {:7} {:7} {:7} {:8} {:7} {:7}",
        "all", whole[0], whole[1], whole[2], whole[3], whole[4], whole[5]
    );
    if let Ok(file) = std::env::var("LILAC_MISTAKES") {
        std::fs::write(file, lines).expect("writes");
    }

    // One of these is one error, and all else is there.
    for name in [
        "no condition",
        "half a condition",
        "no pattern",
        "two patterns",
        "two captures",
        "a capture that is none",
    ] {
        let [made, errors, _, lost, _, around] = all[name];
        assert_eq!((lost, around), (0, 0), "{name}");
        assert!(
            errors * 100 <= made * 102,
            "{name}: {errors} errors for {made}"
        );
    }
    // For the others there is no one right way to go on. When this fails, the table above says where.
    let [made, errors, _, lost, _, around] = whole;
    assert!(errors * 100 <= made * 95, "{errors} errors for {made}");
    assert!(lost * 100 <= made * 10, "{lost} lost for {made}");
    assert!(around * 100 <= made * 25, "{around} around for {made}");
}

/// How far in a line is says something only where something is wrong.
#[test]
fn a_program_that_parses_does_not_go_by_its_lines_beginnings() {
    let kinds = |read: &Read| -> Vec<_> {
        let nodes = read.nodes.iter();
        nodes
            .map(|node| (node.kind, node.part, node.first, node.end))
            .collect()
    };
    for (path, text) in files() {
        let whole = read(&text);
        if whole.errors > 0 {
            continue;
        }
        for seed in seeds(&text) {
            let mut random = Random(seed);
            let mut scrambled = String::new();
            for line in text.lines() {
                scrambled.extend(std::iter::repeat_n(' ', random.below(12)));
                scrambled.push_str(line.trim_start());
                scrambled.push('\n');
            }
            let read = read(&scrambled);
            assert_eq!(read.errors, 0, "{}", path.display());
            assert!(kinds(&read) == kinds(&whole), "{}", path.display());
        }
    }
}
