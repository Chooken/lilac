//! The formatter on all the Lilac code in the repository, on the same code with
//! its layout scrambled, and on made-up programs.
//!
//! `LILAC_SEED=<number>` scrambles and makes up others, and `LILAC_ROUNDS=<number>` as many times as many.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use lilac_format::Problem;
use lilac_lex::Lexer;
use lilac_span::FileId;

fn format(text: &str) -> Result<String, Problem> {
    lilac_format::format(text, FileId(0))
}

/// Every `.lilac` file, in order: what a build made is not in the repository.
fn files() -> Vec<PathBuf> {
    fn walk(folder: &Path, files: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            let is_built = path.file_name().is_some_and(|name| name == "build");
            if path.is_dir() && !is_built {
                walk(&path, files);
            } else if path.extension().is_some_and(|ending| ending == "lilac") {
                files.push(path);
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for folder in [
        "lib",
        "libraries",
        "examples",
        "tests",
        "templates",
        "bench",
    ] {
        walk(&root.join(folder), &mut files);
    }
    files.sort();
    assert!(files.len() > 900, "only {} files", files.len());
    files
}

/// What `LILAC_SEED` and `LILAC_ROUNDS` say: other made-up code than usual, and how many times as much.
fn asked(name: &str, otherwise: u64) -> u64 {
    std::env::var(name).map_or(otherwise, |text| text.parse().expect("a number"))
}

/// The seeds of this run: `count` of them for each round.
fn seeds(count: usize) -> (u64, usize) {
    let rounds = usize::try_from(asked("LILAC_ROUNDS", 1)).expect("small");
    (asked("LILAC_SEED", 0) << 32, count * rounds)
}

/// The same numbers for the same seed.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(0x9e37_79b9_7f4a_7c15);
        ((self.0 >> 33) ^ (self.0 >> 47)) % limit
    }

    fn pick<'a>(&mut self, words: &[&'a str]) -> &'a str {
        let at = self.below(words.len() as u64);
        words[usize::try_from(at).expect("a small number")]
    }
}

/// Lays `text` out twice. `false` when it doesn't parse; anything else is a failure.
fn settles(text: &str, name: &str) -> bool {
    let once = match format(text) {
        Ok(once) => once,
        Err(Problem::Unparsed(_)) => return false,
        Err(Problem::Changed(why)) => panic!("{name}: {why}, from:\n{text}"),
    };
    match format(&once) {
        Ok(twice) if twice == once => true,
        Ok(twice) => panic!("{name}: another layout the second time:\n{once}\n---\n{twice}"),
        Err(problem) => panic!("{name}: {problem:?} the second time:\n{once}"),
    }
}

#[test]
fn every_file_settles() {
    let files = files();
    let results = lilac_span::parallel::each(
        files.len(),
        || (),
        |(), at| {
            let file = &files[at];
            let text = std::fs::read_to_string(file).expect("UTF-8");
            settles(&text, &file.display().to_string())
        },
    );
    for (file, parses) in files.iter().zip(results) {
        let name = file.file_name().expect("a name").to_string_lossy();
        let may_fail = ["fails", "recovers"]
            .iter()
            .any(|word| name.to_lowercase().contains(word));
        assert!(parses || may_fail, "{} does not parse", file.display());
    }
}

/// `text` with the space between its tokens replaced: more, less, or a line break.
fn scrambled(text: &str, random: &mut Random) -> String {
    let (tokens, _) = Lexer::lex_all(text, FileId(0));
    let mut result = String::new();
    let mut end = 0;
    for token in &tokens {
        let (lo, hi) = (token.span.lo.0 as usize, token.span.hi.0 as usize);
        let gap = &text[end..lo];
        let is_plain = gap.trim().is_empty();
        match random.below(12) {
            0 if is_plain && !gap.is_empty() => result.push(' '),
            1 if is_plain && !gap.is_empty() => result.push_str("\n\n\n  "),
            2 if is_plain && !gap.is_empty() => result.push_str(" \n"),
            3 if is_plain && !gap.is_empty() => result.push_str(" // aside\n"),
            _ => result.push_str(gap),
        }
        result.push_str(&text[lo..hi]);
        end = hi;
    }
    result.push_str(&text[end..]);
    result
}

#[test]
fn scrambled_files_settle() {
    let files = files();
    let (first, count) = seeds(files.len());
    let results = lilac_span::parallel::each(
        count,
        || (),
        |(), at| {
            let file = &files[at % files.len()];
            // Git chooses the line ends for each system, and the lengths are the seeds.
            let mut text = std::fs::read_to_string(file).expect("UTF-8");
            text = text.replace("\r\n", "\n");
            let round = (at / files.len()) as u64;
            let mut random = Random(first + (round << 32) + text.len() as u64);
            if random.below(2) == 0 {
                text = text.replace('\n', "\r\n");
            }
            let name = file.display().to_string();
            settles(&scrambled(&text, &mut random), &name)
        },
    );
    let count = results.iter().filter(|parses| **parses).count();
    assert!(count > 400, "only {count} still parsed");
}

/// Writes programs that parse, with little care for how they look.
struct Maker {
    random: Random,
    text: String,
}

impl Maker {
    fn space(&mut self) {
        let space = self
            .random
            .pick(&[" ", " ", " ", "  ", "\n", "\n\n", " // why\n"]);
        self.text.push_str(space);
    }

    fn name(&mut self) {
        let names = [
            "a",
            "b",
            "count",
            "a_rather_long_name_for_a_value",
            "Kind",
            "Outer.inner",
        ];
        let name = self.random.pick(&names);
        self.text.push_str(name);
    }

    fn value(&mut self, depth: u32) {
        let choice = if depth == 0 {
            self.random.below(4)
        } else {
            self.random.below(14)
        };
        match choice {
            0 | 1 => self.name(),
            2 => self.text.push_str("12"),
            3 => {
                let text =
                    self.random
                        .pick(&["\"a { b\"", "$\"{ x }, {f( 1,2 )}\"", "'}'", ".Some"]);
                self.text.push_str(text);
            }
            4..=6 => {
                self.name();
                self.list("(", ")", depth, false);
            }
            7 => {
                self.text.push_str("Kind ");
                self.list("{", "}", depth, true);
            }
            8 => {
                self.text.push_str("Kind ");
                self.list("{", "}", depth, false);
            }
            9 => {
                self.text.push('-');
                self.value(0);
            }
            10 => {
                self.text.push_str("(if ");
                self.name();
                self.space();
                self.text.push_str("then ");
                self.value(depth - 1);
                self.space();
                self.text.push_str("else ");
                self.value(depth - 1);
                self.text.push(')');
            }
            _ => {
                self.text.push('(');
                self.value(depth - 1);
                self.space();
                let operator = self.random.pick(&["+", "-", "*", "==", "and", "or", "<"]);
                write!(self.text, "{operator} ").expect("a string takes text");
                self.value(depth - 1);
                self.text.push(')');
            }
        }
    }

    fn list(&mut self, open: &str, close: &str, depth: u32, has_names: bool) {
        self.text.push_str(open);
        for index in 0..self.random.below(5) {
            if index > 0 {
                self.text.push(',');
                self.space();
            }
            if has_names {
                write!(self.text, "field{index} = ").expect("a string takes text");
            }
            self.value(depth - 1);
        }
        self.text.push_str(close);
    }

    fn block(&mut self, depth: u32) {
        self.text.push('{');
        self.space();
        for _ in 0..self.random.below(if depth == 0 { 2 } else { 12 }) {
            self.statement(depth);
            self.text.push('\n');
            self.space();
        }
        self.text.push('}');
    }

    fn statement(&mut self, depth: u32) {
        let choice = if depth == 0 {
            self.random.below(4)
        } else {
            self.random.below(9)
        };
        match choice {
            0 | 1 => {
                self.text.push_str("work");
                self.list("(", ")", 3, false);
            }
            2 => {
                self.text.push_str("count: Int = ");
                self.value(3);
            }
            3 => {
                self.text.push_str("place = ");
                self.value(2);
            }
            4 | 5 => {
                self.text.push_str("if ");
                self.name();
                self.space();
                self.block(depth - 1);
                if self.random.below(2) == 0 {
                    self.space();
                    self.text.push_str("else ");
                    self.block(depth - 1);
                }
            }
            6 => {
                self.text.push_str("loop if count < 3 ");
                self.block(depth - 1);
            }
            7 => {
                self.text.push_str("match kind { .One ");
                self.block(depth - 1);
                self.space();
                self.text.push_str(".Two => ");
                self.text.push_str("work() } ");
            }
            _ => {
                self.text.push_str("got: Int = work() else ");
                self.block(depth - 1);
            }
        }
    }
}

#[test]
fn made_up_programs_settle() {
    let (first, made) = seeds(3_000);
    let results = lilac_span::parallel::each(
        made,
        || (),
        |(), at| {
            let seed = first + at as u64;
            let mut maker = Maker {
                random: Random(seed),
                text: String::new(),
            };
            for index in 0..3 {
                let doc = maker
                    .random
                    .pick(&["", "/// What it does.\n", "// Aside.\n\n"]);
                write!(maker.text, "{doc}made{index}: function (a: Int) nothing ").expect("text");
                maker.block(3);
                maker.space();
            }
            settles(&maker.text, &format!("seed {seed}"))
        },
    );
    let count = results.iter().filter(|parses| **parses).count();
    assert!(count > made / 6 * 5, "only {count} parse");
}
