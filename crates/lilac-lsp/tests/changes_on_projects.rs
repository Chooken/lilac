//! Random changes of a whole project, of every kind that can be asked for. Each one is refused with a
//! reason, or the compiler has nothing against it, or it says what. Those it has nothing against are then
//! made, one in each file, and the project is checked as a whole: it may have no new problem. And
//! whatever wasn't asked about stays as it was, to the last space.
//!
//! The project is `examples/assets`, with a few of each kind. `LILAC_CHANGE_PROJECT` names another one,
//! `LILAC_MEANING_LIBRARIES` where its libraries are, and `LILAC_CHANGE_COUNT=1000` how many of each kind.
//! `LILAC_CHANGE_SHOW=1` prints each reason. `LILAC_CHANGE_KIND=rename` makes only those, and `LILAC_CHANGE_SEED` begins with others. `LILAC_CHANGE_ASKED=50` asks the compiler only about so many of
//! each kind. Run it in Release with `--nocapture` for the numbers.

mod inside;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use inside::whole::{check, repository};
use lilac_driver::{Keep, Session};
use lilac_lsp::changing::{
    self, edited, extraction, files_read, known_of, AcceptJob, Code, Edit, Extract, FileChange,
    Known, NewText, Place, Way,
};
use lilac_lsp::fs::OverlayFs;
use lilac_lsp::index::Retained;
use lilac_lsp::meaning::Asked;
use lilac_lsp::trees::{Trees, View};
use lilac_manifest::Settings;
use lilac_module::ParsedFiles;
use lilac_span::hash::HashMap;
use lilac_span::FileId;
use lilac_tree::{NodeKind, Part, Tree};
use lsp_types::Url;
use serde_json::Value;

const KINDS: [&str; 18] = [
    "replace",
    "replace_head",
    "wrap",
    "wrap_statements",
    "insert_before",
    "insert_after",
    "insert_first",
    "insert_last",
    "move_beside",
    "move_into",
    "remove",
    "remove_several",
    "set_comment",
    "set_documentation",
    "invert",
    "rename",
    "extract_function",
    "extract_variable",
];

/// Numbers that look random and are the same each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let sides = u64::try_from(sides.max(1)).expect("few");
        usize::try_from(self.0 % sides).expect("small")
    }

    fn pick(&mut self, from: &[usize]) -> Option<usize> {
        from.get(self.roll(from.len())).copied()
    }
}

struct File {
    uri: Url,
    id: FileId,
    path: PathBuf,
    view: Arc<View>,
}

/// A change, and the bytes of each file that may be different: elsewhere only a `using` may be new.
struct Made {
    files: Vec<FileChange>,
    allowed: Option<(usize, usize)>,
    /// What to make of it when it can be refused by the compiler, the best way first.
    ways: Vec<FileChange>,
}

struct Project {
    retained: Retained,
    settings: Settings,
    files: Vec<File>,
    known: Vec<Known>,
    /// How long each edit of a text took, in seconds.
    times: RefCell<Vec<f64>>,
}

impl Project {
    fn code(file: &File) -> Code<'_> {
        Code::new(&file.view.text, &file.view.tree)
    }

    /// A random change of `kind`, or why there is none. `None` when the file has nothing for it.
    #[allow(clippy::too_many_lines)] // One row for each kind.
    fn change(&self, kind: &str, file: &File, dice: &mut Dice) -> Option<Result<Made, String>> {
        let code = Self::code(file);
        let nodes = |is_it: &dyn Fn(usize) -> bool| -> Vec<usize> {
            (1..code.tree.nodes.len())
                .filter(|node| is_it(*node))
                .collect()
        };
        let is_value = |node: usize| {
            let is_code = matches!(
                code.kind(node),
                NodeKind::Name
                    | NodeKind::Call
                    | NodeKind::Member
                    | NodeKind::Binary
                    | NodeKind::Number
                    | NodeKind::Text
                    | NodeKind::Group
                    | NodeKind::Not
                    | NodeKind::IfValue
            );
            is_code
                && !matches!(
                    code.part(node),
                    Part::Name | Part::Callee | Part::Type | Part::Alias
                )
        };
        let is_step =
            |node: usize| code.is_step(node) && code.kind(code.parent(node)) == NodeKind::Block;
        let whole = |node: usize| {
            let lines = code.lines_of(node, node);
            lines.unwrap_or_else(|| code.place(node))
        };
        let number = dice.roll(100_000);
        let mut allowed;
        let mut others = Vec::new();
        let edit = match kind {
            "replace" => {
                let node = dice.pick(&nodes(&is_value))?;
                let other = dice.pick(&nodes(&is_value))?;
                allowed = Some(code.place(node));
                Edit::Replace(node, code.of(other).to_owned())
            }
            "replace_head" => {
                let is_it = |node: usize| {
                    matches!(code.kind(node), NodeKind::If | NodeKind::Loop)
                        && code.child(node, Part::Condition).is_some()
                };
                let node = dice.pick(&nodes(&is_it))?;
                let condition = code.of(code.child(node, Part::Condition)?);
                let word = if code.kind(node) == NodeKind::If {
                    "if"
                } else {
                    "loop if"
                };
                allowed = Some(whole(node));
                Edit::ReplaceHead(node, format!("{word} not not ({condition})"))
            }
            "wrap" => {
                let node = dice.pick(&nodes(&is_value))?;
                allowed = Some(code.place(node));
                Edit::Wrap(
                    node,
                    node,
                    format!("if true then {{}} else {}", code.of(node)),
                )
            }
            "wrap_statements" => {
                let first = dice.pick(&nodes(&is_step))?;
                let last = Self::later(&code, first, dice);
                allowed = Some((whole(first).0, whole(last).1));
                Edit::Wrap(first, last, "if true { {} }".to_owned())
            }
            "insert_before" | "insert_after" => {
                let is_it = |node: usize| code.is_step(node);
                let node = dice.pick(&nodes(&is_it))?;
                let place = if kind == "insert_before" {
                    Place::Before(node)
                } else {
                    Place::After(node)
                };
                allowed = Some(whole(node));
                Edit::Insert(place, step_for(&code, code.parent(node), number)?)
            }
            "insert_first" | "insert_last" => {
                let is_it =
                    |node: usize| matches!(code.kind(node), NodeKind::Block | NodeKind::Members);
                let node = dice.pick(&nodes(&is_it))?;
                let place = if kind == "insert_first" {
                    Place::First(node)
                } else {
                    Place::Last(node)
                };
                allowed = Some(code.place(node));
                Edit::Insert(place, step_for(&code, node, number)?)
            }
            "move_beside" => {
                let is_it = |node: usize| code.is_step(node);
                let node = dice.pick(&nodes(&is_it))?;
                let others = code.children(code.parent(node));
                let other = dice.pick(&others).filter(|other| *other != node)?;
                let (a, b) = (whole(node), whole(other));
                allowed = Some((a.0.min(b.0), a.1.max(b.1)));
                let place = if dice.roll(2) == 0 {
                    Place::Before(other)
                } else {
                    Place::After(other)
                };
                Edit::Move(node, place)
            }
            "move_into" => {
                let node = dice.pick(&nodes(&is_step))?;
                let is_block = |node: usize| code.kind(node) == NodeKind::Block;
                let around = dice.pick(&nodes(&is_block))?;
                let (a, b) = (whole(node), code.place(around));
                allowed = Some((a.0.min(b.0), a.1.max(b.1)));
                let place = if dice.roll(2) == 0 {
                    Place::First(around)
                } else {
                    Place::Last(around)
                };
                Edit::Move(node, place)
            }
            "remove" => {
                let is_it = |node: usize| code.is_step(node) || code.part(node) == Part::Argument;
                let node = dice.pick(&nodes(&is_it))?;
                allowed = Some(whole(node));
                Edit::Remove(node)
            }
            "remove_several" => {
                let is_it = |node: usize| code.is_step(node) || code.part(node) == Part::Argument;
                let mut row = vec![dice.pick(&nodes(&is_it))?];
                let around = code.parent(row[0]);
                while let Some(next) = code.children(around).into_iter().find(|node| {
                    *node > row[row.len() - 1] && code.part(*node) == code.part(row[0])
                }) {
                    row.push(next);
                    if dice.roll(3) == 0 {
                        break;
                    }
                }
                allowed = Some((whole(row[0]).0, whole(row[row.len() - 1]).1));
                others = row[1..].iter().map(|node| Edit::Remove(*node)).collect();
                Edit::Remove(row[0])
            }
            "set_comment" | "set_documentation" => {
                let is_document = kind == "set_documentation";
                let is_it = |node: usize| {
                    let around = code.kind(code.parent(node));
                    code.is_step(node) && (!is_document || around != NodeKind::Block)
                };
                let node = dice.pick(&nodes(&is_it))?;
                allowed = Some(whole(node));
                let words = "What it is for.\n\nAnd a line that is so long that it has to become two lines, since nobody wants to read further than that.";
                let words = if dice.roll(4) == 0 { "" } else { words };
                if is_document {
                    Edit::Document(node, words.to_owned())
                } else {
                    Edit::Comment(node, words.to_owned())
                }
            }
            "invert" => {
                let is_it = |node: usize| {
                    code.kind(node) == NodeKind::If && code.child(node, Part::Else).is_some()
                };
                let node = dice.pick(&nodes(&is_it))?;
                allowed = Some(whole(node));
                match changing::inversion(Some((&self.retained, file.id)), &code, node) {
                    Ok(edit) => edit,
                    Err(why) => return Some(Err(why)),
                }
            }
            "rename" => return self.rename(&code, file, dice),
            _ => return self.extract(kind, &code, file, dice),
        };
        // The white space around it may be another one, and in all of a block that was on one line.
        let text = code.text;
        let block = match &edit {
            Edit::Insert(place, _) | Edit::Move(_, place) => Some(place),
            _ => None,
        };
        let block = block.map(|place| match place {
            Place::Before(node) | Place::After(node) => code.place(code.parent(*node)),
            Place::First(node) | Place::Last(node) => code.place(*node),
        });
        if let Some((start, end)) = block.filter(|(start, end)| !text[*start..*end].contains('\n'))
        {
            allowed = allowed.map(|(from, to)| (from.min(start), to.max(end)));
        }
        allowed = allowed.map(|(start, end)| {
            // An argument has its comma, too.
            let is_between = |letter: char| letter.is_whitespace() || letter == ',';
            let after = text[end..].len() - text[end..].trim_start_matches(is_between).len();
            (
                text[..start].trim_end_matches(is_between).len(),
                end + after,
            )
        });
        let resolved = &self.retained.session.analysis()?.resolved;
        let known = Some((resolved, file.id));
        let start = Instant::now();
        let edits: Vec<Edit> = others.into_iter().chain([edit.clone()]).collect();
        let made = edited(file.uri.clone(), &code, &edits, known);
        self.times.borrow_mut().push(start.elapsed().as_secs_f64());
        if let (Err(_), Edit::Replace(node, _) | Edit::Wrap(node, ..)) = (&made, &edit) {
            if std::env::var_os("LILAC_CHANGE_SHOW").is_some() {
                let (start, end) = (
                    code.line_start(code.place(*node).0),
                    code.line_end(code.place(*node).1),
                );
                println!("    {edit:?} in {}", &code.text[start..end]);
            }
        }
        Some(made.map(|change| Made {
            files: vec![change],
            allowed,
            ways: Vec::new(),
        }))
    }

    /// `first` or a statement a little further on.
    fn later(code: &Code, first: usize, dice: &mut Dice) -> usize {
        let all = code.children(code.parent(first));
        let at = all.iter().position(|step| *step == first).unwrap_or(0);
        let count = (all.len() - at).min(4);
        all[at + dice.roll(count)]
    }

    fn rename(&self, code: &Code, file: &File, dice: &mut Dice) -> Option<Result<Made, String>> {
        let asked = Asked::new(&self.retained, file.id, &file.view, true)?;
        let nodes: Vec<usize> = (1..code.tree.nodes.len())
            .filter(|node| {
                matches!(
                    code.kind(*node),
                    NodeKind::Name | NodeKind::Member | NodeKind::Function
                )
            })
            .collect();
        let node = dice.pick(&nodes)?;
        let target = changing::target_of(&asked, node)?;
        // A name that is in the file already, or a new one.
        let taken = dice.pick(&nodes).map(|node| code.of(node).to_owned());
        let new = taken.filter(|name| {
            dice.roll(3) > 0 && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        });
        let new = new.unwrap_or_else(|| format!("other_{}", dice.roll(100_000)));
        let renamed = changing::rename(
            &self.retained,
            Some(&file.path),
            target,
            &new,
            &self.retained.session.config.libraries,
        );
        let renamed = match renamed {
            Ok(renamed) => renamed,
            Err(why) => return Some(Err(why)),
        };
        let mut files = Vec::new();
        for (id, spans) in renamed.places {
            let uri = self.retained.file_uris.get(&id)?.clone();
            let text = &self.retained.session.source_map.file(id)?.src;
            match changing::renamed_file(uri, text, &spans, &new) {
                Ok(change) => files.push(change),
                Err(why) => return Some(Err(why)),
            }
        }
        Some(Ok(Made {
            files,
            allowed: None,
            ways: Vec::new(),
        }))
    }

    fn extract(
        &self,
        kind: &str,
        code: &Code,
        file: &File,
        dice: &mut Dice,
    ) -> Option<Result<Made, String>> {
        let asked = Asked::new(&self.retained, file.id, &file.view, true)?;
        let is_function = kind == "extract_function";
        let nodes: Vec<usize> = (1..code.tree.nodes.len())
            .filter(|node| {
                if is_function {
                    code.is_step(*node) && code.kind(code.parent(*node)) == NodeKind::Block
                } else {
                    matches!(
                        code.kind(*node),
                        NodeKind::Call
                            | NodeKind::Binary
                            | NodeKind::Member
                            | NodeKind::Number
                            | NodeKind::Text
                    )
                }
            })
            .collect();
        let first = dice.pick(&nodes)?;
        let last = if is_function {
            Self::later(code, first, dice)
        } else {
            first
        };
        let what = if is_function {
            Extract::Function
        } else {
            Extract::Variable
        };
        let ways = extraction(&asked, &file.uri, code, what, (first, last), "part_of_it");
        Some(ways.map(|ways| Made {
            files: Vec::new(),
            allowed: None,
            ways,
        }))
    }

    fn path(uri: &Url) -> PathBuf {
        uri.to_file_path().expect("a path")
    }

    /// The problems of `files`, as `lilac/accepts` finds them, or with `ways` the first of them that has none.
    fn ask(&self, ways: &[&[FileChange]], is_question: bool, parsed: &mut ParsedFiles) -> Value {
        let ways = ways.iter().enumerate().map(|(row, files)| Way {
            files: files
                .iter()
                .map(|file| file.new_text(Self::path(&file.uri)))
                .collect(),
            reply: serde_json::json!({ "way": row }),
        });
        let job = AcceptJob {
            overlay: HashMap::default(),
            read: files_read(&self.retained.session),
            root: self.root(),
            settings: self.settings.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            ways: ways.collect(),
            known: self.known.clone(),
            is_question,
        };
        job.run(parsed).expect("nobody cancels it")
    }

    fn root(&self) -> PathBuf {
        self.settings.root.clone().expect("a root")
    }

    /// What the whole project has against `texts`, in a check from nothing.
    fn check_whole(&self, texts: &[NewText]) -> Vec<String> {
        let overlay: HashMap<PathBuf, String> = texts
            .iter()
            .flat_map(|text| {
                let whole = text.path.canonicalize().expect("it is there");
                [
                    (text.path.clone(), text.after.clone()),
                    (whole, text.after.clone()),
                ]
            })
            .collect();
        let mut session = Session::new();
        session.configure(&self.settings);
        session.config.keep_analysis = Keep::Partial;
        session.config.check_arms = true;
        let _ = session.compile_project(&self.root(), &mut OverlayFs { overlay: &overlay });
        let mut known = self.known.clone();
        let mut found = Vec::new();
        for problem in session.diags.diagnostics() {
            for own in known_of(std::slice::from_ref(problem)) {
                if let Some(at) = known.iter().position(|known| *known == own) {
                    known.swap_remove(at);
                    continue;
                }
                let label = problem.labels.iter().find(|label| label.primary);
                let place = label.map(|label| session.source_map.location(label.span));
                found.push(format!("{} {} at {place:?}", own.0, own.1));
            }
        }
        found
    }
}

/// Something that can always stand among what `around` holds.
fn step_for(code: &Code, around: usize, number: usize) -> Option<String> {
    match code.kind(around) {
        NodeKind::Block => Some(format!("_spare_{number}: Int = {number}")),
        NodeKind::File | NodeKind::Members => {
            Some(format!("spare_{number}: function () Int => {number}"))
        }
        _ => None,
    }
}

/// Checks that `change` is what its edits say, that these stay where they may be, that the way back leads back, and that no
/// comment outside of them is lost.
fn check_text(kind: &str, change: &FileChange, allowed: Option<(usize, usize)>) {
    let before = &change.before;
    let row = change.written();
    let after = changing::put_back(before, &row).expect("it is for this text");
    assert_eq!(after, change.changed.text, "{kind}");

    let mut back = after.clone();
    for cut in change.cuts.iter().rev() {
        let moved: isize = change
            .cuts
            .iter()
            .filter(|other| other.start < cut.start)
            .map(|cut| {
                isize::try_from(cut.text.len()).expect("small")
                    - isize::try_from(cut.end - cut.start).expect("small")
            })
            .sum();
        let start = cut.start.checked_add_signed(moved).expect("in it");
        back.replace_range(start..start + cut.text.len(), &before[cut.start..cut.end]);
        if let Some((from, to)) = allowed {
            let is_using = cut.start == cut.end && cut.text.starts_with("using ");
            let is_there = from <= cut.start && cut.end <= to;
            assert!(
                is_using || is_there,
                "{kind} changes {cut:?}, not only {from}..{to}: {:?}, allowed {:?}",
                &before[cut.start..cut.end],
                &before[from..to]
            );
        }
    }
    assert_eq!(&back, before, "{kind}");

    let mistakes = |text: &str| Tree::read_with_mistakes(text).1.len();
    assert!(mistakes(&after) <= mistakes(before), "{kind}: {after}");
}

#[derive(Default)]
struct Count {
    accepted: usize,
    refused: BTreeMap<String, usize>,
    problems: BTreeMap<String, usize>,
    not_asked: usize,
    slowest: f64,
    all: f64,
}

/// A reason without what is particular to it.
fn plain(why: &str) -> String {
    let parts = why.lines().next().unwrap_or_default().split('`');
    let parts = parts
        .enumerate()
        .map(|(row, part)| if row % 2 == 1 { "…" } else { part });
    parts.collect::<Vec<_>>().join("`")
}

fn number_of(name: &str, otherwise: usize) -> usize {
    std::env::var(name).map_or(otherwise, |text| text.parse().expect("a number"))
}

#[test]
#[allow(clippy::too_many_lines)] // Most of it tells what came of it.
fn random_changes_compile_or_say_why_not() {
    let folder = std::env::var_os("LILAC_CHANGE_PROJECT")
        .map_or_else(|| repository().join("examples/assets"), PathBuf::from);
    let count = number_of("LILAC_CHANGE_COUNT", 2);
    let asked_about = number_of("LILAC_CHANGE_ASKED", count);
    let (retained, settings) = check(&folder);
    let known = known_of(retained.session.diags.diagnostics());
    let folder = folder.canonicalize().expect("a folder");
    let mut trees = Trees::default();
    let mut files = Vec::new();
    for (uri, file) in &retained.uri_files {
        let path = uri.to_file_path().expect("a path");
        if path
            .canonicalize()
            .is_ok_and(|path| path.starts_with(&folder))
            && path.extension().is_some_and(|end| end == "lilac")
        {
            let text = &*retained.session.source_map.file(*file).expect("it").src;
            let view = trees.view(uri, text, text, |_| true);
            files.push(File {
                uri: uri.clone(),
                id: *file,
                path,
                view,
            });
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let project = Project {
        retained,
        settings,
        files,
        known,
        times: RefCell::default(),
    };
    println!(
        "{} files, {} problems before",
        project.files.len(),
        project.known.len()
    );

    let mut dice = Dice(
        0x9e37_79b9_7f4a_7c15 ^ u64::try_from(number_of("LILAC_CHANGE_SEED", 0)).expect("small"),
    );
    let mut parsed = ParsedFiles::default();
    let mut good: Vec<(String, Vec<NewText>)> = Vec::new();
    let mut unsound: Vec<String> = Vec::new();
    let only = std::env::var("LILAC_CHANGE_KIND").ok();
    for kind in KINDS {
        if only.as_deref().is_some_and(|only| only != kind) {
            continue;
        }
        let mut counted = Count::default();
        let mut made = 0;
        let mut rolls = 0;
        while made < count && rolls < count * 50 {
            rolls += 1;
            let file = &project.files[dice.roll(project.files.len())];
            let change = match project.change(kind, file, &mut dice) {
                None => continue,
                Some(Err(why)) => {
                    made += 1;
                    if std::env::var_os("LILAC_CHANGE_SHOW").is_some() {
                        println!("    {why}");
                    }
                    assert!(!why.is_empty(), "{kind}");
                    *counted.refused.entry(plain(&why)).or_default() += 1;
                    continue;
                }
                Some(Ok(change)) => change,
            };
            made += 1;
            for file in change.files.iter().chain(&change.ways) {
                check_text(kind, file, change.allowed);
            }
            if made > asked_about {
                counted.not_asked += 1;
                continue;
            }

            let start = Instant::now();
            let is_question = change.ways.is_empty();
            let ways: Vec<&[FileChange]> = if is_question {
                vec![&change.files]
            } else {
                change.ways.iter().map(std::slice::from_ref).collect()
            };
            let ask = AssertUnwindSafe(|| project.ask(&ways, is_question, &mut parsed));
            let Ok(answer) = catch_unwind(ask) else {
                let edits: Vec<_> = ways.iter().map(|files| files[0].written()).collect();
                unsound.push(format!("{kind}: the compiler failed at {edits:?}"));
                continue;
            };
            let time = start.elapsed().as_secs_f64();
            counted.all += time;
            counted.slowest = counted.slowest.max(time);
            let problem = answer["problems"][0]["message"]
                .as_str()
                .or(answer["why"].as_str());
            if let Some(problem) = problem {
                // Whoever asks for these wrote no mistake into them.
                if kind == "rename" || kind == "invert" {
                    let edits: Vec<_> = change.files.iter().map(FileChange::written).collect();
                    unsound.push(format!("{kind}: {problem} with {edits:?}"));
                }
                *counted.problems.entry(plain(problem)).or_default() += 1;
                continue;
            }
            counted.accepted += 1;
            let chosen = ways[usize::try_from(answer["way"].as_u64().unwrap_or(0)).expect("small")];
            let texts = chosen
                .iter()
                .map(|file| file.new_text(Project::path(&file.uri)))
                .collect();
            good.push((format!("{kind} in {}", file.path.display()), texts));
        }
        let asked = made.min(asked_about).max(1);
        println!(
            "{kind}: {made} made, {} accepted, {} refused, {} with problems, {} not asked about; {:.0} ms on average, at most {:.0} ms",
            counted.accepted,
            counted.refused.values().sum::<usize>(),
            counted.problems.values().sum::<usize>(),
            counted.not_asked,
            1e3 * counted.all / f64::from(u32::try_from(asked).expect("few")),
            1e3 * counted.slowest
        );
        for (what, reasons) in [
            ("refused", &counted.refused),
            ("problem", &counted.problems),
        ] {
            let mut reasons: Vec<_> = reasons.iter().collect();
            reasons.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
            for (why, count) in reasons.iter().take(8) {
                println!("    {what} {count}: {why}");
            }
        }
    }
    let mut times = project.times.take();
    times.sort_by(f64::total_cmp);
    if let (Some(most), count) = (times.last(), times.len()) {
        let (middle, late) = (times[count / 2], times[count * 99 / 100]);
        println!(
            "an edit takes {:.1} ms, 99 of 100 less than {:.1} ms, at most {:.1} ms",
            1e3 * middle,
            1e3 * late,
            1e3 * most
        );
    }
    let mut wrong = check_good(&project, good);
    wrong.append(&mut unsound);
    assert!(
        wrong.is_empty(),
        "these should have done or been refused:\n{}",
        wrong.join("\n")
    );
}

/// Makes the accepted changes, as many at once as are in different files, and gives those with problems.
fn check_good(project: &Project, good: Vec<(String, Vec<NewText>)>) -> Vec<String> {
    let mut left = good;
    let mut wrong = Vec::new();
    let mut checks = 0;
    let all = left.len();
    while !left.is_empty() {
        let mut taken: Vec<PathBuf> = Vec::new();
        let mut now = Vec::new();
        let mut later = Vec::new();
        for (name, texts) in left {
            if texts.iter().any(|text| taken.contains(&text.path)) {
                later.push((name, texts));
            } else {
                taken.extend(texts.iter().map(|text| text.path.clone()));
                now.push((name, texts));
            }
        }
        left = later;
        checks += 1;
        let texts: Vec<NewText> = now.iter().flat_map(|(_, texts)| texts.clone()).collect();
        if project.check_whole(&texts).is_empty() {
            continue;
        }
        // One of them, or two that only go wrong together.
        for (name, texts) in now {
            let found = project.check_whole(&texts);
            checks += 1;
            if !found.is_empty() {
                wrong.push(format!("{name}: {}", found.join("; ")));
            }
        }
    }
    println!(
        "{all} accepted changes made, in {checks} checks of the whole project; {} were wrong",
        wrong.len()
    );
    wrong
}
