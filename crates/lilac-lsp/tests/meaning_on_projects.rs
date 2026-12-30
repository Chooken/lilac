//! `lilac/meaning` and `lilac/fits` on a whole project: how much is known, how well what fits is
//! ordered, and how long it takes. For the order each value is asked for as if it weren't there,
//! and the list looked through for it.
//!
//! The project is `examples/assets`, which is quick. `LILAC_MEANING_PROJECT` names another one,
//! `LILAC_MEANING_LIBRARIES` where its libraries are (`Name=folder;Name=folder`), and
//! `LILAC_MEANING_EVERY=20` asks about every 20th value only. Run it in Release with
//! `--nocapture` for the numbers. `LILAC_MEANING_OFF=1` only checks, without keeping anything.

mod inside;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use inside::numbers;
use lilac_lsp::compile::Job;
use lilac_lsp::documents::Documents;
use lilac_lsp::index::Retained;
use lilac_lsp::manifest;
use lilac_lsp::meaning::Asked;
use lilac_lsp::trees::{Trees, View};
use lilac_manifest::{Overrides, Settings};
use lilac_tree::{NodeKind, Part};
use serde_json::{json, Value};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn check(folder: &Path) -> Retained {
    let bundled = repository().join("lib");
    let given = std::env::var("LILAC_MEANING_LIBRARIES").unwrap_or_default();
    let libraries = given.split(';').filter_map(|one| one.split_once('='));
    let libraries: Vec<(String, PathBuf)> = libraries
        .map(|(name, folder)| (name.to_owned(), PathBuf::from(folder)))
        .collect();
    let file = manifest::read(folder, Some(&bundled)).expect("it has a lilac.toml");
    let overrides = Overrides {
        libraries: libraries.clone(),
        ..Overrides::default()
    };
    let target = lilac_driver::Target::host();
    let settings = Settings::resolve(file.manifest.as_ref(), &overrides, target);
    let job = Job {
        generation: 0,
        documents: Documents::default(),
        root: settings.root.clone().or_else(|| Some(folder.to_owned())),
        settings,
        setting_libraries: libraries,
        manifest: None,
        cancel: Arc::new(AtomicBool::new(false)),
        capture_lir: false,
        bundled: Some(bundled),
        keep_meaning: std::env::var_os("LILAC_MEANING_OFF").is_none(),
        planted: None,
    };
    let start = Instant::now();
    let compiled = job.run().expect("nobody cancels it");
    println!("checked in {:.2} s", start.elapsed().as_secs_f64());
    compiled.project.expect("a project")
}

/// The code before the first bracket, without white space and generic arguments.
fn head(code: &str) -> String {
    let code = code.strip_prefix("ref ").unwrap_or(code);
    let (mut head, mut depth) = (String::new(), 0);
    for letter in code.chars() {
        match letter {
            '(' => break,
            '[' => depth += 1,
            ']' => depth -= 1,
            _ if depth == 0 && !letter.is_whitespace() => head.push(letter),
            _ => {}
        }
    }
    head
}

/// Whether `code` is a way to write `wanted`: `.new` for `List[Int].new` too.
fn is_same(code: &str, wanted: &str) -> bool {
    let is_type = |name: &str| name.starts_with(char::is_uppercase);
    code == wanted
        || code.starts_with('.')
            && wanted
                .strip_suffix(code)
                .is_some_and(|owner| is_type(owner.rsplit('.').next().unwrap_or(owner)))
}

/// `count` of `all`, in percent.
fn percent(count: usize, all: usize) -> f64 {
    let number = |count: usize| f64::from(u32::try_from(count).expect("not so many"));
    100.0 * number(count) / number(all.max(1))
}

/// How long something took each time, in milliseconds, and in which file.
#[derive(Default)]
struct Times(Vec<(f64, String)>);

impl Times {
    fn measure(&mut self, name: &str, ask: impl FnOnce() -> Value) -> Value {
        let start = Instant::now();
        let reply = ask();
        let time = start.elapsed().as_secs_f64() * 1e3;
        self.0.push((time, name.to_owned()));
        reply
    }

    fn tell(&mut self, what: &str) {
        self.0.sort_by(|a, b| a.0.total_cmp(&b.0));
        let count = self.0.len();
        if let Some((slowest, name)) = self.0.last() {
            let (middle, late) = (self.0[count / 2].0, self.0[count * 99 / 100].0);
            println!("{what}: {count} times, middle {middle:.2} ms, 99 of 100 in {late:.2} ms, at most {slowest:.2} ms ({name})");
        }
    }
}

/// Where in their lists the values were that really stand there.
#[derive(Default)]
struct Ranks(Vec<Option<usize>>);

impl Ranks {
    fn tell(&self, kind: &str) {
        let found: Vec<usize> = self.0.iter().filter_map(|rank| *rank).collect();
        let before = |most: usize| {
            let count = found.iter().filter(|rank| **rank < most).count();
            percent(count, found.len())
        };
        println!(
            "{kind}: {} asked, {} aren't there; of the others first {:.1}%, in the first five {:.1}%, in the first ten {:.1}%",
            self.0.len(),
            self.0.len() - found.len(),
            before(1),
            before(5),
            before(10)
        );
    }
}

/// What the files of a project came to.
#[derive(Default)]
struct Found {
    known: usize,
    /// Values without a type, by what they are and why, with an example.
    unknown: BTreeMap<String, (usize, String)>,
    ranks: BTreeMap<&'static str, Ranks>,
    turn: usize,
    meaning: Times,
    slots: Times,
    fits: Times,
}

impl Found {
    fn count_types(&mut self, name: &str, view: &View, reply: &Value) {
        let mut node = 0;
        for row in numbers(reply["nodes"].as_str().expect("rows")).chunks(5) {
            node += usize::try_from(row[0]).expect("a node");
            if row[1] > 0 {
                self.known += 1;
            } else if row[4] > 0 {
                let reason = usize::try_from(row[4] - 1).expect("a row");
                let reason = reply["reasons"][reason].as_str().expect("a text");
                let (start, end) = view.tree.place(node);
                let line = view.text[..start].lines().count();
                let own = &view.tree.nodes[node];
                let what = format!("{:?} as {:?}: {reason:.50}", own.kind, own.part);
                let code = &view.text[start..end].replace('\n', " ");
                let example = format!("{name}:{line} {code:.60}");
                self.unknown.entry(what).or_insert((0, example)).0 += 1;
            }
        }
    }

    fn rank_values(&mut self, name: &str, view: &View, asked: &Asked, every: usize) {
        for (at, node) in view.tree.nodes.iter().enumerate() {
            let kind = match node.kind {
                NodeKind::Name => "a name",
                NodeKind::Member => "a member",
                NodeKind::Tag => "a variant",
                NodeKind::Call => "a call",
                _ => continue,
            };
            let is_other = matches!(
                node.part,
                Part::Name | Part::Type | Part::Callee | Part::Owner | Part::Target
            );
            if is_other {
                continue;
            }
            self.turn += 1;
            if !self.turn.is_multiple_of(every) {
                continue;
            }
            let ask = |most: usize| json!({ "nodes": [view.ids[at]], "most": most });
            let few = || asked.answer("lilac/fits", &ask(50));
            if self.fits.measure(name, few)["fits"].is_null() {
                continue;
            }
            let reply = asked.answer("lilac/fits", &ask(1_000_000));
            let fits = reply["fits"].as_array().expect("a list");
            let (start, end) = view.tree.place(at);
            let wanted = head(&view.text[start..end]);
            let is_it = |fit: &Value| is_same(&head(fit["code"].as_str().expect("code")), &wanted);
            let ranks = self.ranks.entry(kind).or_default();
            ranks.0.push(fits.iter().position(is_it));
        }
    }

    fn tell(&mut self) {
        println!("{} values have a type", self.known);
        for (what, (count, example)) in &self.unknown {
            println!("  {count} {what}: {example}");
        }
        for (kind, ranks) in &self.ranks {
            ranks.tell(kind);
        }
        self.meaning.tell("meaning");
        self.slots.tell("slots");
        self.fits.tell("fits");
    }
}

#[test]
fn what_is_known_of_a_project() {
    let folder = std::env::var_os("LILAC_MEANING_PROJECT")
        .map_or_else(|| repository().join("examples/assets"), PathBuf::from);
    let every = std::env::var("LILAC_MEANING_EVERY");
    let every = every.map_or(1, |every| every.parse().expect("a number"));
    let retained = check(&folder);
    let errors = retained.session.diags.error_count();
    println!("{errors} errors");
    if std::env::var_os("LILAC_MEANING_OFF").is_some() {
        return;
    }

    let folder = folder.canonicalize().expect("a folder");
    let mut trees = Trees::default();
    let mut found = Found::default();
    let mut files: Vec<_> = retained.uri_files.iter().collect();
    files.sort_by_key(|(_, file)| file.0);
    for (uri, file) in files {
        let path = uri.to_file_path().expect("a path");
        if !path
            .canonicalize()
            .is_ok_and(|path| path.starts_with(&folder))
        {
            continue;
        }
        let name = path.file_name().expect("a name").to_string_lossy();
        let text = &*retained.session.source_map.file(*file).expect("it").src;
        let view = trees.view(uri, text, text, |_| true);
        let asked = Asked::new(&retained, *file, &view, true).expect("it was checked");
        let whole = || asked.answer("lilac/meaning", &json!({}));
        let reply = found.meaning.measure(&name, whole);
        found.count_types(&name, &view, &reply);
        let slots = || asked.answer("lilac/slots", &json!({ "type": "Int" }));
        let reply = found.slots.measure(&name, slots);
        assert!(reply["slots"].is_array(), "{reply}");
        found.rank_values(&name, &view, &asked, every);
    }
    found.tell();

    let unknown: usize = found.unknown.values().map(|(count, _)| count).sum();
    if errors == 0 {
        let known = percent(found.known, found.known + unknown);
        assert!(known > 99.0, "{known}% of the values have a type");
    }
    let names = &found.ranks["a name"].0;
    let near = names
        .iter()
        .filter(|rank| rank.is_some_and(|rank| rank < 5));
    let near = percent(near.count(), names.len());
    assert!(near > 75.0, "{near}% of the names are among the first five");
}
