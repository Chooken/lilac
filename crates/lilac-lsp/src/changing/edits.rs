//! The edits that somebody can ask for (`CodeEdit` in `libraries/Lilac`), each as places in the text.
//!
//! What belongs to a node goes with it: the comments right above it, and one behind it on its line.

use lilac_tree::{NodeKind, Part};
use serde_json::Value;

use super::invert::{opposite_of, Opposite};
use super::layout::{depth_of, Beside, Lines, What};
#[cfg(test)]
use super::text::Changed;
use super::text::{is_body, is_value, Code, Cut, Want, Wanted};

/// A place among the things that a body or a list holds.
#[derive(Clone, Copy, Debug)]
pub enum Place {
    Before(usize),
    After(usize),
    First(usize),
    Last(usize),
}

/// One edit, by the rows of nodes in the tree.
#[derive(Clone, Debug)]
pub enum Edit {
    Replace(usize, String),
    ReplaceHead(usize, String),
    Wrap(usize, usize, String),
    Insert(Place, String),
    Move(usize, Place),
    Remove(usize),
    Comment(usize, String),
    Document(usize, String),
    Invert(usize, Opposite),
}

/// The longest line of a comment.
const LONGEST: usize = lilac_format::LINE_LIMIT;

/// What stands for the code that is wrapped while the rest is laid out.
const WRAPPED: &str = "wrapped_code_";

const NOTHING: &str = "There is nothing to put there";
pub const SHARES: &str = "It shares its line with something else";

impl Edit {
    /// Reads one of a request. `row` gives a node's row by its number.
    pub fn from_json(json: &Value, row: impl Fn(&Value) -> Option<usize>) -> Result<Self, String> {
        const GONE: &str = "That isn't in the code any more";
        let node = row(&json["node"]).ok_or(GONE)?;
        let code = || json["code"].as_str().unwrap_or_default().to_owned();
        let place = || {
            let other = json.get("at").map_or(Some(node), &row).ok_or(GONE)?;
            Ok::<_, String>(match json["place"].as_str() {
                Some("before") => Place::Before(other),
                Some("first") => Place::First(other),
                Some("last") => Place::Last(other),
                _ => Place::After(other),
            })
        };
        Ok(match json["do"].as_str().unwrap_or_default() {
            "replace" => Self::Replace(node, code()),
            "replaceHead" => Self::ReplaceHead(node, code()),
            "wrap" => {
                let last = json.get("last").map_or(Some(node), &row).ok_or(GONE)?;
                Self::Wrap(node, last, code())
            }
            "insert" => Self::Insert(place()?, code()),
            "move" => Self::Move(node, place()?),
            "remove" => Self::Remove(node),
            "comment" => Self::Comment(node, code()),
            "document" => Self::Document(node, code()),
            "invert" => Self::Invert(node, Opposite::Sign),
            other => return Err(format!("There is no edit called `{other}`")),
        })
    }

    /// Its cuts in `code`, once they are known to do nothing else.
    pub fn cuts(&self, code: &Code) -> Result<Vec<Cut>, String> {
        self.cuts_with(code, &[])
    }

    /// The same when all of `leaving` go in the same change.
    fn cuts_with(&self, code: &Code, leaving: &[usize]) -> Result<Vec<Cut>, String> {
        let mut why = None;
        for cuts in self.ways(code, leaving)? {
            match code.apply(&cuts) {
                Ok(_) => return Ok(cuts),
                Err(reason) => why = why.or(Some(reason)),
            }
        }
        Err(why.unwrap_or_else(|| "That can't be done".to_owned()))
    }

    /// The ways to do it, the best first: the later ones have brackets.
    fn ways(&self, code: &Code, leaving: &[usize]) -> Result<Vec<Vec<Cut>>, String> {
        let one = |cuts: Result<Vec<Cut>, String>| cuts.map(|cuts| vec![cuts]);
        match self {
            Self::Replace(node, new) => code.replace(*node, new),
            Self::ReplaceHead(node, new) => one(code.replace_head(*node, new)),
            Self::Wrap(first, last, new) => code.wrap(*first, *last, new),
            Self::Insert(place, new) => one(code.insert(*place, new)),
            Self::Move(node, place) => one(code.move_to(*node, *place, leaving)),
            Self::Remove(node) => one(code.remove(*node, leaving)),
            Self::Comment(node, text) => one(code.comment(*node, text, false)),
            Self::Document(node, text) => one(code.comment(*node, text, true)),
            Self::Invert(node, opposite) => code.invert(*node, *opposite),
        }
    }

    /// The node that is no longer where it was after it.
    fn leaving(&self, code: &Code) -> Option<usize> {
        match self {
            Self::Remove(node) => Some(*node),
            Self::Move(node, place) => {
                let gap = code.gap(*place).ok()?;
                (!code.is_beside(*node, &gap)).then_some(*node)
            }
            _ => None,
        }
    }
}

/// All of `edits` at once. Each is about `code` as it is.
pub fn cuts_of(code: &Code, edits: &[Edit]) -> Result<Vec<Cut>, String> {
    let leaving: Vec<usize> = edits.iter().filter_map(|edit| edit.leaving(code)).collect();
    let mut cuts = Vec::new();
    for edit in edits {
        cuts.extend(edit.cuts_with(code, &leaving)?);
    }
    Ok(cuts)
}

/// The text with all of `edits`.
#[cfg(test)]
pub fn change(code: &Code, edits: &[Edit]) -> Result<Changed, String> {
    code.apply(&cuts_of(code, edits)?)
}

/// `lines`, each behind `lead` and with `newline` at its end.
fn joined(lines: &[String], lead: &str, newline: &str) -> String {
    let mut text = String::new();
    for line in lines {
        if !line.is_empty() {
            text.push_str(lead);
            text.push_str(line);
        }
        text.push_str(newline);
    }
    text
}

/// Where among its neighbours something new goes.
struct Gap {
    /// The body or the call around.
    around: usize,
    before: Option<usize>,
    after: Option<usize>,
}

impl Code<'_> {
    // ---- In place of something ----

    fn replace(&self, node: usize, new: &str) -> Result<Vec<Vec<Cut>>, String> {
        let new = new.trim();
        if new.is_empty() {
            return Err(NOTHING.to_owned());
        }
        let (start, end) = self.place(node);
        let (kind, part) = (self.kind(node), self.part(node));
        if node == 0 {
            return Err("All of a file is replaced by its text".to_owned());
        }
        if self.is_step(node) {
            let body = self.kind(self.parent(node));
            let lead = self.lead(start);
            let lines = self.lay_out_steps(new, self.parent(node), lead, Beside::default());
            let text = joined(&lines.written, lead, self.newline);
            let text = text.trim_start_matches([' ', '\t']).trim_end();
            return Ok(vec![vec![
                Cut::new(start, end, text).wants(Wanted::Steps(body))
            ]]);
        }
        if kind == NodeKind::Name && !is_name(new) && matches!(part, Part::Name | Part::Alias) {
            return Err(format!("`{new}` can't be a name"));
        }
        let is_plain = part == Part::Name
            || is_body(kind)
            || !is_value(kind) && !matches!(kind, NodeKind::Type | NodeKind::FieldValue);
        let text = if is_plain {
            new.to_owned()
        } else {
            self.lay_out_value(new, What::of(kind, part), self.lead(start))
        };
        let wanted = if is_body(kind) {
            Wanted::Node(kind, part)
        } else if is_value(kind) {
            Wanted::Value(part)
        } else {
            Wanted::One(part)
        };
        let mut ways = vec![vec![Cut::new(start, end, text.clone()).wants(wanted)]];
        if is_value(kind) && part != Part::Name {
            let cut = Cut::new(start, end, format!("({text})"));
            ways.push(vec![cut.wants(Wanted::Node(NodeKind::Group, part))]);
        }
        Ok(ways)
    }

    /// Everything of `node` before what is in its braces.
    fn replace_head(&self, node: usize, new: &str) -> Result<Vec<Cut>, String> {
        let new = new.trim();
        if new.is_empty() {
            return Err(NOTHING.to_owned());
        }
        let body = self.tree.children(node).find(|child| {
            is_body(self.kind(*child)) && matches!(self.part(*child), Part::Body | Part::Else)
        });
        let body = body.ok_or("It has nothing in braces, so replace all of it")?;
        let (start, _) = self.place(node);
        let (open, _) = self.place(body);
        let lead = self.lead(start);
        let whole = format!("{new} {{\n}}");
        let head = if self.is_step(node) {
            let lines = self.lay_out_steps(&whole, self.parent(node), lead, Beside::default());
            let text = joined(&lines.written, lead, self.newline);
            let end = text.rfind('{');
            end.map(|end| text[..end].trim().to_owned())
        } else {
            None
        };
        let head = head.unwrap_or_else(|| new.to_owned());
        let mut cut = Cut::new(start, open, format!("{head} "));
        // The bodies behind it have to stay, which `apply` sees to.
        cut.wants.clear();
        Ok(vec![cut])
    }

    /// `first` to `last` where `new` has its first `{}`.
    fn wrap(&self, first: usize, last: usize, new: &str) -> Result<Vec<Vec<Cut>>, String> {
        let Some(hole) = new.find("{}") else {
            return Err("It says nowhere where the code goes: `{}` is the place".to_owned());
        };
        let whole = format!("{}{WRAPPED}{}", &new[..hole], &new[hole + 2..]);
        if first != last || self.is_step(first) {
            let cuts = self.wrap_steps(first, last, &whole)?;
            return Ok(vec![cuts]);
        }

        let (start, end) = self.place(first);
        let part = self.part(first);
        if !is_value(self.kind(first)) || part == Part::Name {
            return Err("Only values and statements can be put into something".to_owned());
        }
        let text = self.lay_out_value(
            whole.trim(),
            What::of(self.kind(first), part),
            self.lead(start),
        );
        let hole = text.find(WRAPPED).ok_or("That can't be laid out")?;
        let (before, after) = (&text[..hole], &text[hole + WRAPPED.len()..]);
        let own = self.of(first);

        let mut ways = Vec::new();
        for (open, close) in [("", ""), ("(", ")")] {
            for (inner_open, inner_close) in [("", ""), ("(", ")")] {
                let head = format!("{open}{before}");
                let inner = format!("{inner_open}{own}{inner_close}");
                let mut cut = Cut::new(start, end, format!("{head}{inner}{after}{close}"));
                cut = cut.wants(if open.is_empty() {
                    Wanted::Value(part)
                } else {
                    Wanted::Node(NodeKind::Group, part)
                });
                cut.wants.push(Want {
                    start: head.len(),
                    end: head.len() + inner.len(),
                    kind: if inner_open.is_empty() {
                        Wanted::AnyValue
                    } else {
                        Wanted::AnyGroup
                    },
                    is_made: false,
                });
                ways.push(vec![cut]);
            }
        }
        Ok(ways)
    }

    fn wrap_steps(&self, first: usize, last: usize, whole: &str) -> Result<Vec<Cut>, String> {
        let around = self.parent(first);
        if !self.is_step(first)
            || !self.is_step(last)
            || self.parent(last) != around
            || last < first
        {
            return Err("These don't stand one after the other".to_owned());
        }
        let (start, end) = self.lines_of(first, last).ok_or(SHARES)?;
        let lead = self.lead(self.place(first).0);
        let lines = self
            .lay_out_steps(whole, around, lead, Beside::default())
            .written;
        let is_hole = |line: &String| line.trim() == WRAPPED;
        if !lines.iter().any(is_hole) {
            return Err("The place for statements, `{}`, needs a line of its own".to_owned());
        }
        let own = &self.text[start..end];
        let mut text = String::new();
        for line in &lines {
            if is_hole(line) {
                let inner = &line[..line.len() - WRAPPED.len()];
                text.push_str(&self.led(own, lead, &format!("{lead}{inner}")));
            } else {
                text.push_str(&joined(std::slice::from_ref(line), lead, self.newline));
            }
        }
        let cut = Cut::new(start, end, text).wants(Wanted::Steps(self.kind(around)));
        Ok(vec![cut])
    }

    /// Whole lines `text` that are indented by `old`, indented by `new`.
    pub(super) fn led(&self, text: &str, old: &str, new: &str) -> String {
        let mut led = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            if line.trim().is_empty() {
                led.push_str(line);
                continue;
            }
            let own = line.strip_prefix(old);
            led.push_str(new);
            led.push_str(own.unwrap_or_else(|| line.trim_start_matches([' ', '\t'])));
        }
        if !led.ends_with('\n') {
            led.push_str(self.newline);
        }
        led
    }

    fn lay_out_steps(&self, new: &str, body: usize, lead: &str, beside: Beside) -> Lines {
        let around = self.kind(self.parent(body));
        self.lay_out(new, self.kind(body), around, depth_of(lead), beside)
    }

    // ---- Beside something, or in it ----

    /// The body in `node`, or what else holds several things.
    fn holder(&self, node: usize) -> Option<usize> {
        if is_body(self.kind(node)) || matches!(self.kind(node), NodeKind::Call | NodeKind::Build) {
            return Some(node);
        }
        self.child(node, Part::Body)
            .filter(|body| is_body(self.kind(*body)))
    }

    /// What `node`'s neighbours are, and it: one of a body or of a list with commas.
    fn row_of(&self, node: usize) -> Vec<usize> {
        let around = self.parent(node);
        let children = self.children(around);
        if is_body(self.kind(around)) {
            return children;
        }
        let is_like = |other: &usize| self.part(*other) == self.part(node);
        children.into_iter().filter(is_like).collect()
    }

    fn gap(&self, place: Place) -> Result<Gap, String> {
        match place {
            Place::Before(node) | Place::After(node) => {
                let row = self.row_of(node);
                let at = row.iter().position(|other| *other == node).unwrap_or(0);
                let is_after = matches!(place, Place::After(_));
                let at = at + usize::from(is_after);
                Ok(Gap {
                    around: self.parent(node),
                    before: at.checked_sub(1).map(|at| row[at]),
                    after: row.get(at).copied(),
                })
            }
            Place::First(node) | Place::Last(node) => {
                let around = self.holder(node).ok_or("Nothing can be put into it")?;
                let mut row = self.children(around);
                if !is_body(self.kind(around)) {
                    row.retain(|child| {
                        !matches!(
                            self.part(*child),
                            Part::Callee | Part::Type | Part::GenericArgument
                        )
                    });
                }
                let is_first = matches!(place, Place::First(_));
                Ok(Gap {
                    around,
                    before: row.last().copied().filter(|_| !is_first),
                    after: row.first().copied().filter(|_| is_first),
                })
            }
        }
    }

    fn insert(&self, place: Place, new: &str) -> Result<Vec<Cut>, String> {
        if new.trim().is_empty() {
            return Err(NOTHING.to_owned());
        }
        let gap = self.gap(place)?;
        if is_body(self.kind(gap.around)) {
            self.insert_step(place, &gap, new, None)
        } else {
            self.insert_part(place, &gap, new)
        }
    }

    /// Puts the lines `whole`, which are indented by `lead`, at `place` as they are.
    pub fn put_step(&self, place: Place, whole: &str, lead: &str) -> Result<Vec<Cut>, String> {
        let gap = self.gap(place)?;
        self.insert_step(place, &gap, whole, Some((whole, lead)))
    }

    /// Puts statements into a body: `new`, or `whole`, lines that stay as they are but for what they are
    /// indented by.
    fn insert_step(
        &self,
        place: Place,
        gap: &Gap,
        new: &str,
        whole: Option<(&str, &str)>,
    ) -> Result<Vec<Cut>, String> {
        let body = gap.around;
        let wanted = Wanted::Steps(self.kind(body));
        let row = self.children(body);
        let has_lines = self
            .inside(body)
            .is_none_or(|(open, close)| body == 0 || self.text[open..close].contains('\n'));
        if row.is_empty() || !has_lines {
            return self.open_body(gap, &row, new, wanted);
        }
        let begins_line = |node: &usize| {
            let (start, _) = self.place(*node);
            self.lead(start).len() == start - self.line_start(start)
        };
        let near = gap.before.iter().chain(&gap.after).chain(&row);
        let lead = match near.copied().find(begins_line) {
            Some(beside) => self.lead(self.place(beside).0).to_owned(),
            None => format!("{}{}", self.lead(self.place(body).0), self.unit),
        };
        let lead = lead.as_str();
        let own = |node: Option<usize>| node.map(|node| self.of(node));
        let lines = self.lay_out_steps(
            new,
            body,
            lead,
            Beside {
                before: own(gap.before),
                after: own(gap.after),
            },
        );
        let at = match (place, gap.before, gap.after) {
            (Place::Before(_) | Place::First(_), _, Some(after)) => self.line_of_first(after),
            (_, Some(before), _) => self.line_behind(before),
            (_, _, Some(after)) => self.line_of_first(after),
            _ => None,
        };
        let Some(at) = at else {
            return self.insert_in_line(gap, &lines, whole, lead, wanted);
        };

        let is_apart_before = self.before_gap(at) < at;
        let is_apart_after = self.after_gap(at) > at && at < self.text.len();
        let mut text = String::new();
        if at == self.text.len() && !self.text.is_empty() && !self.text.ends_with('\n') {
            text.push_str(self.newline);
        }
        if gap.before.is_some() && lines.is_apart_before && !is_apart_before {
            text.push_str(self.newline);
        }
        let start = text.len();
        match whole {
            Some((whole, old)) => text.push_str(&self.led(whole, old, lead)),
            None => text.push_str(&joined(&lines.written, lead, self.newline)),
        }
        let end = text.len();
        if gap.after.is_some() && lines.is_apart_after && !is_apart_after {
            text.push_str(self.newline);
        }
        let mut cut = Cut::new(at, at, text);
        cut.wants.push(Want {
            start,
            end,
            kind: wanted,
            is_made: true,
        });
        Ok(vec![cut])
    }

    /// Puts statements between two things that share a line, which so end up on lines of their own.
    /// Both stay as they are.
    fn insert_in_line(
        &self,
        gap: &Gap,
        lines: &Lines,
        whole: Option<(&str, &str)>,
        lead: &str,
        wanted: Wanted,
    ) -> Result<Vec<Cut>, String> {
        let body = gap.around;
        let (open, close) = match self.inside(body) {
            Some(inside) if body != 0 => inside,
            _ => (0, self.text.len()),
        };
        let from = gap.before.map_or(open, |node| self.place(node).1);
        let to = gap.after.map_or(close, |node| self.place(node).0);
        if self.has_comment(from, to) || !self.text[from..to].trim().is_empty() {
            return Err(SHARES.to_owned());
        }

        let mut text = self.newline.to_owned();
        if gap.before.is_some() && lines.is_apart_before {
            text.push_str(self.newline);
        }
        let start = text.len();
        match whole {
            Some((whole, old)) => text.push_str(&self.led(whole, old, lead)),
            None => text.push_str(&joined(&lines.written, lead, self.newline)),
        }
        let end = text.len();
        if gap.after.is_some() {
            if lines.is_apart_after {
                text.push_str(self.newline);
            }
            text.push_str(lead);
        } else if body != 0 {
            text.push_str(self.lead(self.place(body).0));
        }
        let mut cut = Cut::new(from, to, text);
        cut.wants.push(Want {
            start,
            end,
            kind: wanted,
            is_made: true,
        });
        Ok(vec![cut])
    }

    /// Puts statements into a body that is empty, or has all it holds on one line, which then gets
    /// lines.
    fn open_body(
        &self,
        gap: &Gap,
        row: &[usize],
        new: &str,
        wanted: Wanted,
    ) -> Result<Vec<Cut>, String> {
        let body = gap.around;
        if body == 0 {
            let lines = self.lay_out(new, NodeKind::File, NodeKind::File, 0, Beside::default());
            let mut text = joined(&lines.written, "", self.newline);
            let at = self.text.len();
            if !self.text.is_empty() {
                let is_ended = self.text.ends_with('\n');
                text = self.newline.repeat(2 - usize::from(is_ended)) + &text;
            }
            return Ok(vec![Cut::new(at, at, text).wants(wanted)]);
        }
        let (open, close) = self.inside(body).ok_or("It has no braces")?;
        let outer = self.lead(open);
        let lead = format!("{outer}{}", self.unit);
        if self.has_comment(open, close) {
            let line = self.line_start(close);
            if !row.is_empty() || !self.text[line..close].trim().is_empty() {
                return Err(SHARES.to_owned());
            }
            // Behind the comments.
            let lines = self.lay_out_steps(new, body, &lead, Beside::default());
            return Ok(vec![Cut::new(
                line,
                line,
                joined(&lines.written, &lead, self.newline),
            )
            .wants(wanted)]);
        }

        let mut all = Vec::new();
        let at = gap.before.map_or(0, |before| {
            row.iter()
                .position(|node| *node == before)
                .map_or(0, |at| at + 1)
        });
        all.extend(row[..at].iter().map(|node| self.of(*node)));
        all.push(new);
        all.extend(row[at..].iter().map(|node| self.of(*node)));
        let mut text = self.newline.to_owned();
        let mut own = (0, 0);
        for (row, step) in all.iter().enumerate() {
            let lines = self.lay_out_steps(step, body, &lead, Beside::default());
            let start = text.len();
            text.push_str(&joined(&lines.written, &lead, self.newline));
            if row == at {
                own = (start, text.len());
            }
        }
        text.push_str(outer);
        let mut cut = Cut::new(open, close, text);
        cut.wants.push(Want {
            start: own.0,
            end: own.1,
            kind: wanted,
            is_made: true,
        });
        Ok(vec![cut])
    }

    /// Puts something into a list with commas: an argument, a parameter, a field's value.
    fn insert_part(&self, place: Place, gap: &Gap, new: &str) -> Result<Vec<Cut>, String> {
        let is_behind = matches!(place, Place::After(_) | Place::Last(_));
        let beside = if is_behind { gap.before } else { gap.after };
        let part = beside.map_or(
            if self.kind(gap.around) == NodeKind::Call {
                Part::Argument
            } else {
                Part::Item
            },
            |node| self.part(node),
        );
        let is_list = matches!(
            part,
            Part::Argument
                | Part::Parameter
                | Part::Out
                | Part::Failure
                | Part::Item
                | Part::GenericArgument
                | Part::GenericParameter
                | Part::Capture
                | Part::ElseCapture
        );
        if !is_list {
            return Err("Nothing can stand beside it".to_owned());
        }
        let own = Want {
            start: 0,
            end: 0,
            kind: Wanted::One(part),
            is_made: true,
        };
        let Some(beside) = beside else {
            let (open, close) = self
                .inside(gap.around)
                .ok_or("Nothing can be put into it")?;
            if self.has_comment(open, close) {
                return Err(SHARES.to_owned());
            }
            let is_build = self.kind(gap.around) == NodeKind::Build;
            let what = if is_build {
                What::Field
            } else {
                What::Argument
            };
            let text = self.lay_out_value(new, what, self.lead(open));
            let space = if is_build { " " } else { "" };
            let mut cut = Cut::new(open, close, format!("{space}{text}{space}"));
            // Of a list of values nobody knows yet what each will be to it.
            if !is_build {
                cut.wants.push(Want {
                    start: 0,
                    end: text.len(),
                    ..own
                });
            }
            return Ok(vec![cut]);
        };

        let (start, end) = self.place(beside);
        let lead = self.lead(start);
        let text = self.lay_out_value(new, What::of(self.kind(beside), part), lead);
        let is_first_on_line = self.text[self.line_start(start)..start].trim().is_empty();
        let row = self.row_of(beside);
        let has_commas = row.len() < 2 && self.kind(gap.around) != NodeKind::Build
            || row.windows(2).any(|two| {
                self.comma_between(self.place(two[0]).1, self.place(two[1]).0)
                    .is_some()
            });
        let line = format!("{}{lead}", self.newline);
        let gap_text = if is_first_on_line && has_commas {
            format!(",{line}")
        } else if is_first_on_line {
            line
        } else {
            ", ".to_owned()
        };
        let cut = if is_behind {
            let mut cut = Cut::new(end, end, format!("{gap_text}{text}"));
            cut.wants.push(Want {
                start: gap_text.len(),
                end: gap_text.len() + text.len(),
                ..own
            });
            cut
        } else {
            let mut cut = Cut::new(start, start, format!("{text}{gap_text}"));
            cut.wants.push(Want {
                start: 0,
                end: text.len(),
                ..own
            });
            cut
        };
        Ok(vec![cut])
    }

    // ---- Away, and somewhere else ----

    fn remove(&self, node: usize, leaving: &[usize]) -> Result<Vec<Cut>, String> {
        if node == 0 {
            return Err("All of a file can't be taken out of it".to_owned());
        }
        if self.is_step(node) {
            return Ok(vec![self.without_step(node, leaving)]);
        }
        let around = self.parent(node);
        let (start, end) = self.place(node);
        if self.part(node) == Part::Else {
            // With the `else`, behind what is before it.
            let row = self.children(around);
            let before = row
                .iter()
                .rev()
                .find(|other| self.place(**other).1 <= start);
            let from = before.map_or(start, |before| self.place(*before).1);
            if matches!(
                self.kind(around),
                NodeKind::If | NodeKind::Match | NodeKind::Loop
            ) {
                return Ok(vec![Cut::new(from, end, "")]);
            }
        }
        let row = self.row_of(node);
        let is_list = matches!(
            self.part(node),
            Part::Argument
                | Part::Parameter
                | Part::Item
                | Part::GenericArgument
                | Part::GenericParameter
                | Part::Out
                | Part::Failure
        );
        if !is_list || self.kind(around) == NodeKind::Format {
            return Err(
                "Something has to stand here, so put something else in its place".to_owned(),
            );
        }

        // Those that go together are one cut, which is the first one's.
        let (first, last) = run_of(&row, node, leaving, |_, _| true);
        if row[first] != node {
            return Ok(Vec::new());
        }
        let end = self.place(row[last]).1.max(end);
        if self.has_comment(start, end) && first < last {
            return Err(SHARES.to_owned());
        }
        if let Some(next) = row.get(last + 1) {
            let next = self.place(*next).0;
            if self.has_comment(end, next) {
                return Err(SHARES.to_owned());
            }
            return Ok(vec![Cut::new(start, next, "")]);
        }
        if let Some(before) = first.checked_sub(1).map(|at| row[at]) {
            let before = self.place(before).1;
            if self.has_comment(before, start) {
                return Err(SHARES.to_owned());
            }
            return Ok(vec![Cut::new(before, end, "")]);
        }
        // All there are, with the comma behind them.
        let (open, close) = self
            .inside(around)
            .filter(|(open, close)| *open <= start && end <= *close)
            .unwrap_or((start, end));
        let is_all = self.text[open..start].trim().is_empty()
            && self.text[end..close]
                .trim_matches([' ', '\t', '\r', '\n', ','])
                .is_empty();
        let (start, end) = if is_all { (open, close) } else { (start, end) };
        Ok(vec![Cut::new(start, end, "")])
    }

    /// What goes with a statement: its lines, and one of the gaps around them. Of several of `leaving` that
    /// follow each other, each takes the gap before it, and the outer ones what one alone would.
    fn without_step(&self, node: usize, leaving: &[usize]) -> Cut {
        let body = self.parent(node);
        let row = self.children(body);
        let (first, last) = run_of(&row, node, leaving, |one, other| {
            match (self.lines_of(one, one), self.lines_of(other, other)) {
                (Some((_, end)), Some((start, _))) => self.text[end..start].trim().is_empty(),
                _ => false,
            }
        });
        let of = |node: usize| {
            self.lines_of(node, node)
                .unwrap_or_else(|| self.place(node))
        };
        let own = |start: usize, end: usize| {
            let at = row.iter().position(|other| *other == node).unwrap_or(first);
            let start = if at == first {
                start
            } else {
                of(row[at - 1]).1
            };
            Cut::new(start, if at == last { end } else { of(node).1 }, "")
        };
        if let (true, Some((open, close)), true) =
            (last - first + 1 == row.len(), self.inside(body), body != 0)
        {
            let inner = (of(row[first]).0, of(row[last]).1);
            let is_all = self.text[open..inner.0.max(open)].trim().is_empty()
                && self.text[inner.1.min(close)..close].trim().is_empty();
            if is_all {
                return own(open, close);
            }
        }
        let run = (self.lines_of(node, node)).map(|_| (of(row[first]).0, of(row[last]).1));
        let Some((start, end)) = run else {
            let is_before_gone = first > 0 && leaving.contains(&row[first - 1]);
            return self.without_part_of_line(node, body, is_before_gone);
        };
        let before = self.before_gap(start);
        let after = self.after_gap(end);
        let is_first =
            first == 0 && !self.has_comment(self.inside(body).map_or(0, |(open, _)| open), start);
        let is_last = last + 1 == row.len()
            && !self.has_comment(
                end,
                self.inside(body)
                    .map_or(self.text.len(), |(_, close)| close),
            );
        if is_last {
            own(before, end)
        } else if is_first || before < start {
            own(start, after)
        } else {
            own(start, end)
        }
    }

    /// What goes with a statement of `body` that shares its line: all of the line that is its own. What
    /// is left stands as if it had never been there.
    fn without_part_of_line(&self, node: usize, body: usize, is_before_gone: bool) -> Cut {
        let (start, end) = self.place(node);
        let (open, close) = match self.inside(body) {
            Some(inside) if body != 0 => inside,
            _ => (0, self.text.len()),
        };
        match (self.line_of_first(node), self.line_behind(node)) {
            // The brace gets the line, as far in as what it ends.
            (Some(line), None) if self.text[end..close].trim().is_empty() => {
                let line = if is_before_gone {
                    line
                } else {
                    self.before_gap(line)
                };
                Cut::new(line, close, self.lead(self.place(body).0))
            }
            (None, Some(line)) => {
                let before = self.text[..start].trim_end().len();
                if before == open {
                    return Cut::new(before, self.after_gap(line), self.newline);
                }
                Cut::new(before, self.text[..line].trim_end().len(), "")
            }
            (line, _) => {
                let rest = self.text[end..].trim_start_matches([' ', '\t']);
                let behind = self.text.len() - rest.len();
                match line {
                    Some(line) => Cut::new(line, behind, self.lead(start)),
                    None => Cut::new(start, behind, ""),
                }
            }
        }
    }

    /// Whether `node` stays among the same neighbours when it goes to `gap`, but for changing places
    /// with one.
    fn is_beside(&self, node: usize, gap: &Gap) -> bool {
        let row = self.row_of(node);
        let near = |other: Option<usize>| {
            let at = row.iter().position(|own| Some(*own) == other)?;
            let own = row.iter().position(|own| *own == node)?;
            Some(at.abs_diff(own) <= 1)
        };
        near(gap.before) == Some(true) || near(gap.after) == Some(true)
    }

    fn move_to(&self, node: usize, place: Place, leaving: &[usize]) -> Result<Vec<Cut>, String> {
        let (Place::Before(other) | Place::After(other) | Place::First(other) | Place::Last(other)) =
            place;
        if self.is_inside(other, node) {
            return Err("It can't go into itself".to_owned());
        }
        let gap = self.gap(place)?;
        if gap.before == Some(node) || gap.after == Some(node) {
            return Ok(Vec::new());
        }
        let row = self.row_of(node);
        let is_step = self.is_step(node);
        if is_step != is_body(self.kind(gap.around)) {
            return Err("It can't stand there".to_owned());
        }

        // Two that follow each other change places, and what is between them stays.
        let at = row.iter().position(|other| *other == node).unwrap_or(0);
        let next = row
            .get(at + 1)
            .copied()
            .filter(|next| gap.before == Some(*next));
        let last = at
            .checked_sub(1)
            .map(|at| row[at])
            .filter(|last| gap.after == Some(*last));
        if let Some((first, second)) = next
            .map(|next| (node, next))
            .or(last.map(|last| (last, node)))
        {
            let lines = |node: usize| {
                if is_step {
                    self.lines_of(node, node)
                } else {
                    Some(self.place(node))
                }
            };
            if let (Some(one), Some(other)) = (lines(first), lines(second)) {
                return Ok(self.swap(
                    one,
                    other,
                    first == node,
                    is_step.then_some(self.kind(gap.around)),
                ));
            }
        }

        let own = self.of(node);
        if !is_step {
            let mut cuts = self.remove(node, leaving)?;
            cuts.extend(self.insert_part(place, &gap, own)?);
            return Ok(cuts);
        }
        // With its comments, also when it has no line of its own.
        let (start, end) = self.place(node);
        let start = self.line_of_first(node).unwrap_or(start);
        let end = self.line_behind(node).unwrap_or(end);
        let mut cuts = vec![self.without_step(node, leaving)];
        let lead = self.lead(self.place(node).0);
        let whole = (&self.text[start..end], lead);
        cuts.extend(self.insert_step(place, &gap, own, Some(whole))?);
        Ok(cuts)
    }

    fn swap(
        &self,
        one: (usize, usize),
        other: (usize, usize),
        is_first: bool,
        body: Option<NodeKind>,
    ) -> Vec<Cut> {
        let piece = |place: (usize, usize)| {
            let mut text = self.text[place.0..place.1].to_owned();
            // The last line of a file may have no ending.
            if body.is_some() && !text.ends_with('\n') {
                text.push_str(self.newline);
            }
            text
        };
        let (one_text, other_text) = (piece(one), piece(other));
        let between = &self.text[one.1..other.0];
        let text = format!("{other_text}{between}{one_text}");
        let moved = if is_first {
            (other_text.len() + between.len(), text.len())
        } else {
            (0, other_text.len())
        };
        let mut cut = Cut::new(one.0, other.1, text);
        if let Some(body) = body {
            cut.wants.push(Want {
                start: moved.0,
                end: moved.1,
                kind: Wanted::Steps(body),
                is_made: true,
            });
        }
        vec![cut]
    }

    // ---- What is written about it ----

    /// The `//` lines above `node`, or the `///` lines for `is_doc`.
    fn comment(&self, node: usize, text: &str, is_doc: bool) -> Result<Vec<Cut>, String> {
        let (start, _) = self.lines_of(node, node).ok_or(SHARES)?;
        let (own, _) = self.place(node);
        let lead = self.lead(own);
        let sign = if is_doc { "///" } else { "//" };
        let lines: Vec<String> = if is_doc {
            // It is Markdown, whose lines mean something.
            let lines = text
                .trim()
                .lines()
                .map(|line| format!("/// {}", line.trim_end()).trim_end().to_owned());
            lines.collect()
        } else {
            broken(text, sign, LONGEST.saturating_sub(lead.len()))
        };
        let lines = if text.trim().is_empty() {
            Vec::new()
        } else {
            lines
        };
        let new = joined(&lines, lead, self.newline);

        let is_like = |piece: &usize| {
            let (start, _) = (self.tree.pieces[*piece].start as usize, 0);
            let text = &self.text[start..];
            (text.starts_with("///") && !text.starts_with("////")) == is_doc
        };
        let old: Vec<usize> = self.comments(node).filter(is_like).collect();
        let line = |piece: usize| {
            let at = self.tree.pieces[piece].start as usize;
            (self.line_start(at), self.line_end(at))
        };
        let Some((first, rest)) = old.split_first() else {
            let at = if is_doc { self.line_start(own) } else { start };
            return Ok(if new.is_empty() {
                Vec::new()
            } else {
                vec![Cut::new(at, at, new)]
            });
        };
        let (from, mut to) = line(*first);
        let mut cuts = Vec::new();
        for piece in rest {
            let (start, end) = line(*piece);
            if start == to {
                to = end;
            } else {
                cuts.push(Cut::new(start, end, ""));
            }
        }
        cuts.push(Cut::new(from, to, new));
        Ok(cuts)
    }

    // ---- The other way round ----

    fn invert(&self, node: usize, opposite: Opposite) -> Result<Vec<Vec<Cut>>, String> {
        if !matches!(self.kind(node), NodeKind::If | NodeKind::IfValue) {
            return Err("Only an `if` can be turned around".to_owned());
        }
        let row = self.children(node);
        let takes = |child: &usize| matches!(self.part(*child), Part::Capture | Part::ElseCapture);
        if row.iter().any(takes) {
            return Err(
                "It takes something out of what it asks, so it can't be turned around".to_owned(),
            );
        }
        let (Some(condition), Some(body), Some(other)) = (
            self.child(node, Part::Condition),
            self.child(node, Part::Body),
            self.child(node, Part::Else),
        ) else {
            return Err("It has no `else`".to_owned());
        };
        if matches!(self.kind(other), NodeKind::If | NodeKind::IfValue) {
            return Err("It goes on with another `if`".to_owned());
        }
        let put = |at: usize, text: String, kind: Wanted| {
            let (start, end) = self.place(at);
            let mut cut = Cut::new(start, end, text).wants(kind);
            cut.wants[0].is_made = false;
            cut
        };
        let ways = self
            .opposites(condition, opposite)
            .into_iter()
            .map(|condition_text| {
                let is_block = self.kind(node) == NodeKind::If;
                let kind = |part| {
                    if is_block {
                        Wanted::Node(NodeKind::Block, part)
                    } else {
                        Wanted::Value(part)
                    }
                };
                vec![
                    put(condition, condition_text, Wanted::Value(Part::Condition)),
                    put(body, self.of(other).to_owned(), kind(Part::Body)),
                    put(other, self.of(body).to_owned(), kind(Part::Else)),
                ]
            });
        Ok(ways.collect())
    }

    /// What is true when the value `node` isn't.
    fn opposites(&self, node: usize, how: Opposite) -> Vec<String> {
        let own = self.of(node);
        if self.kind(node) == NodeKind::Not {
            if let Some(value) = self.child(node, Part::Value) {
                return vec![self.of(value).to_owned()];
            }
        }
        let inner = self.unwrapped(node);
        if let Some((left, sign, right)) = self.comparison(inner).filter(|_| how == Opposite::Sign)
        {
            if let Some((other, _)) = opposite_of(sign.trim()) {
                let sign = sign.replacen(sign.trim(), other, 1);
                let turned = format!("{}{sign}{}", self.of(left), self.of(right));
                // With the brackets around it, if it has any.
                let ((start, end), (from, to)) = (self.place(node), self.place(inner));
                let (before, after) = (&self.text[start..from], &self.text[to..end]);
                return vec![format!("{before}{turned}{after}")];
            }
        }
        if self.kind(node) == NodeKind::Binary {
            return vec![format!("not ({own})")];
        }
        vec![format!("not {own}"), format!("not ({own})")]
    }

    /// What is in the brackets of `node`, if that is all it is.
    pub(super) fn unwrapped(&self, node: usize) -> usize {
        let mut inner = node;
        while self.kind(inner) == NodeKind::Group {
            match self.children(inner)[..] {
                [only] => inner = only,
                _ => break,
            }
        }
        inner
    }

    /// The two sides of `node`, and what is between them.
    pub(super) fn comparison(&self, node: usize) -> Option<(usize, &str, usize)> {
        if self.kind(node) != NodeKind::Binary {
            return None;
        }
        let (left, right) = (
            self.child(node, Part::Left)?,
            self.child(node, Part::Right)?,
        );
        let between = &self.text[self.place(left).1..self.place(right).0];
        Some((left, between, right))
    }
}

/// The first and the last of those in `row` around `node` that are in `leaving`, as places in the row.
/// `is_together` says whether nothing but white space is between two neighbours.
fn run_of(
    row: &[usize],
    node: usize,
    leaving: &[usize],
    is_together: impl Fn(usize, usize) -> bool,
) -> (usize, usize) {
    let own = row.iter().position(|other| *other == node).unwrap_or(0);
    let goes = |at: usize| row.get(at).is_some_and(|node| leaving.contains(node));
    let (mut first, mut last) = (own, own);
    while first > 0 && goes(first - 1) && is_together(row[first - 1], row[first]) {
        first -= 1;
    }
    while goes(last + 1) && is_together(row[last], row[last + 1]) {
        last += 1;
    }
    (first, last)
}

/// Whether `text` can be the name of something.
pub fn is_name(text: &str) -> bool {
    crate::context::is_identifier(text)
}

/// `text` as comment lines of at most `width` letters.
fn broken(text: &str, sign: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for part in text.trim().lines() {
        let mut line = sign.to_owned();
        for word in part.split_whitespace() {
            let is_full = line.chars().count() + 1 + word.chars().count() > width;
            if is_full && line != sign {
                lines.push(std::mem::replace(&mut line, sign.to_owned()));
            }
            line.push(' ');
            line.push_str(word);
        }
        lines.push(line);
    }
    lines
}
