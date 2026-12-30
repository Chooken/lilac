//! New code as `lilac fmt` would write it where it goes.
//!
//! The formatter lays out files, so the code is put into a small one of its own, at the same
//! depth and between the same neighbours, and is taken out of it again.

use lilac_span::FileId;
use lilac_tree::{NodeKind, Part, Tree};

use super::text::{is_body, Code};

/// Lines that are put into a file, without what each is indented by.
#[derive(Debug, Default)]
pub struct Lines {
    pub written: Vec<String>,
    /// Whether an empty line belongs before them, or behind.
    pub is_apart_before: bool,
    pub is_apart_after: bool,
}

/// What is next to new code.
#[derive(Clone, Copy, Default)]
pub struct Beside<'a> {
    pub before: Option<&'a str>,
    pub after: Option<&'a str>,
}

/// How deep a file for this goes at most. Deeper code is only broken a little later.
const DEEPEST: usize = 20;

/// How many levels a line that begins with `lead` is indented.
pub fn depth_of(lead: &str) -> usize {
    let width: usize = lead
        .chars()
        .map(|letter| if letter == '\t' { 4 } else { 1 })
        .sum();
    width.div_ceil(4)
}

/// The beginning and the end of a file in which something that is `kind` inside of `around` is
/// `depth` levels in, and how many bodies are around it there.
fn frame(kind: NodeKind, around: NodeKind, depth: usize) -> (String, String, usize) {
    let mut open = String::new();
    let depth = depth.min(DEEPEST);
    let mut nest = 0;
    let mut add = |line: &str| {
        open.push_str(line);
        nest += 1;
    };
    match kind {
        NodeKind::Members => {
            add(if around == NodeKind::Either {
                "T: either {\n"
            } else {
                "T: structure {\n"
            });
            (1..depth).for_each(|_| add("private {\n"));
        }
        NodeKind::Items => (0..depth.max(1)).for_each(|_| add("private {\n")),
        NodeKind::Arms => {
            add("f: function () nothing {\n");
            (2..depth).for_each(|_| add("loop {\n"));
            add("match x {\n");
        }
        NodeKind::File => {}
        _ => {
            add("f: function () nothing {\n");
            (1..depth).for_each(|_| add("loop {\n"));
        }
    }
    (open, "\n}".repeat(nest) + "\n", nest)
}

/// The body that `nest` others are around.
fn innermost(tree: &Tree, nest: usize) -> Option<usize> {
    let mut found = 0;
    for _ in 0..nest {
        found = (found + 1..tree.nodes[found].next as usize)
            .find(|node| is_body(tree.nodes[*node].kind))?;
    }
    Some(found)
}

/// `line` without the `nest` levels of the small file, and with the levels that are left written
/// as `unit`.
fn relative(line: &str, nest: usize, unit: &str) -> String {
    let own = line.trim_start_matches(' ');
    let width = (line.len() - own.len()).saturating_sub(nest * 4);
    format!("{}{}{own}", unit.repeat(width / 4), " ".repeat(width % 4))
}

impl Code<'_> {
    /// The lines of `steps`, which go `depth` levels deep into a body of `kind` in `around`. As they are written when they
    /// can't be laid out.
    pub fn lay_out(
        &self,
        steps: &str,
        kind: NodeKind,
        around: NodeKind,
        depth: usize,
        beside: Beside,
    ) -> Lines {
        let steps = steps.replace("\r\n", "\n");
        let steps = steps.trim_matches('\n').trim_end();
        [beside, Beside::default()]
            .into_iter()
            .find_map(|beside| self.lay_out_beside(steps, kind, around, depth, beside))
            .unwrap_or_else(|| Lines {
                written: steps.lines().map(str::to_owned).collect(),
                ..Lines::default()
            })
    }

    fn lay_out_beside(
        &self,
        steps: &str,
        kind: NodeKind,
        around: NodeKind,
        depth: usize,
        beside: Beside,
    ) -> Option<Lines> {
        let (open, close, nest) = frame(kind, around, depth);
        let neighbour = |text: Option<&str>| text.map(|text| text.replace("\r\n", "\n"));
        let (before, after) = (neighbour(beside.before), neighbour(beside.after));
        let mut text = open;
        if let Some(before) = &before {
            text.push_str(before);
            text.push('\n');
        }
        text.push_str(steps);
        text.push('\n');
        text.push_str(after.as_deref().unwrap_or_default());
        text.push_str(&close);

        let text = lilac_format::format(&text, FileId(0)).ok()?;
        let tree = Tree::read(&text);
        let body = innermost(&tree, nest)?;
        let all: Vec<usize> = tree.children(body).collect();
        let small = Code::new(&text, &tree);

        let begin = if before.is_some() {
            small.line_end(small.place(*all.first()?).1)
        } else if body == 0 {
            0
        } else {
            small.line_end(small.inside(body)?.0)
        };
        let end = if after.is_some() {
            small.line_start(small.place(*all.last()?).0)
        } else if body == 0 {
            text.len()
        } else {
            small.line_start(small.inside(body)?.1)
        };
        let mut lines: Vec<&str> = text.get(begin..end)?.lines().collect();
        let is_empty = |line: Option<&&str>| line.is_some_and(|line| line.trim().is_empty());
        let mut laid_out = Lines::default();
        while is_empty(lines.first()) {
            lines.remove(0);
            laid_out.is_apart_before = before.is_some();
        }
        while is_empty(lines.last()) {
            lines.pop();
            laid_out.is_apart_after = after.is_some();
        }
        laid_out.written = lines
            .into_iter()
            .map(|line| relative(line, nest, &self.unit))
            .collect();
        Some(laid_out)
    }

    /// `code` as it goes in place of something that is `what`, on a line that begins with `lead`.
    pub fn lay_out_value(&self, code: &str, what: What, lead: &str) -> String {
        let code = code.replace("\r\n", "\n");
        let code = code.trim();
        let laid_out = self.lay_out_part(code, what, depth_of(lead));
        // As it was written when the parser takes it for something else, or for several things.
        let laid_out = laid_out.filter(|laid_out| letters(laid_out).eq(letters(code)));
        let mut lines = laid_out.as_deref().unwrap_or(code).lines();
        let mut text = lines.next().unwrap_or_default().to_owned();
        for line in lines {
            text.push_str(self.newline);
            if !line.is_empty() && laid_out.is_some() {
                text.push_str(lead);
            }
            text.push_str(line);
        }
        text
    }

    fn lay_out_part(&self, code: &str, what: What, depth: usize) -> Option<String> {
        let (before, after, part) = match what {
            What::Type => ("v: ", " = 1", Part::Type),
            // Elsewhere a closure can't be.
            What::Argument => ("v(", ")", Part::Argument),
            What::Field => ("v = T { ", " }", Part::Item),
            What::Value => ("v = ", "", Part::Value),
        };
        let (open, close, nest) = frame(NodeKind::Block, NodeKind::Function, depth);
        let text = format!("{open}{before}{code}{after}{close}");
        let text = lilac_format::format(&text, FileId(0)).ok()?;
        let tree = Tree::read(&text);
        let step = tree.children(innermost(&tree, nest)?).next()?;
        let mut inside = step + 1..tree.nodes[step].next as usize;
        let node = inside.find(|node| tree.nodes[*node].part == part)?;
        let (start, end) = tree.place(node);
        let mut lines = text[start..end].lines();
        let mut laid_out = lines.next()?.to_owned();
        for line in lines {
            laid_out.push('\n');
            laid_out.push_str(&relative(line, nest, &self.unit));
        }
        Some(laid_out)
    }
}

/// What a piece of code is that is no statement.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Value,
    Type,
    Argument,
    /// `name = value` in a `{ … }`.
    Field,
}

impl What {
    pub fn of(kind: NodeKind, part: Part) -> Self {
        match (kind, part) {
            (NodeKind::Type, _) => Self::Type,
            (NodeKind::FieldValue, _) => Self::Field,
            (_, Part::Argument) => Self::Argument,
            _ => Self::Value,
        }
    }
}

/// All that the formatter never changes.
fn letters(code: &str) -> impl Iterator<Item = char> + '_ {
    code.chars()
        .filter(|letter| !letter.is_whitespace() && *letter != ',')
}
