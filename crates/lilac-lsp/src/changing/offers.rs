//! The changes that an editor offers for what is selected in it: a function of some statements, a name for a
//! value, and an `if` turned around.
//!
//! What to offer comes from the text alone, so that a menu costs nothing. The first two only
//! say what they would do. Whoever picks one has it worked out then, from a check of its own
//! ([`ExtractJob`]): that knows what an editor's checks don't keep.

use std::path::PathBuf;

use lilac_error::Diagnostic;
use lilac_module::ParsedFiles;
use lilac_span::FileId;
use lilac_tree::{NodeKind, Part, Tree};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionParams, Range, TextEdit, Url, WorkspaceEdit,
};
use serde_json::{json, Value};

use super::text::{is_value, Code};
use super::{
    asks_for_failure, edited, extraction, files_read, known_of, stamp, AcceptJob, Edit, Extract,
    FileChange, Way,
};
use crate::compile::Job;
use crate::convert::LineIndex;
use crate::handlers::file_for;
use crate::index::Retained;
use crate::meaning::{Asked, NOT_CHECKED};
use crate::roots::canonical_file_uri;
use crate::trees::Trees;

/// What `params` selects can be changed to. With `can_resolve`, whoever asks also has the answers worked out
/// that aren't there yet. `known` is the last check of the file.
#[must_use]
pub fn offers(
    params: &CodeActionParams,
    lines: &LineIndex,
    can_resolve: bool,
    known: Option<(&Retained, FileId)>,
) -> Vec<CodeAction> {
    let only = params.context.only.as_ref();
    let wants = |kind: &CodeActionKind| {
        only.is_none_or(|only| {
            let mut only = only.iter();
            only.any(|only| kind.as_str().starts_with(only.as_str()))
        })
    };
    let place = (
        lines.offset(params.range.start),
        lines.offset(params.range.end),
    );
    let (Some(start), Some(end)) = place else {
        return Vec::new();
    };
    let is_selected = start < end;
    let wants_function = can_resolve && is_selected && wants(&CodeActionKind::REFACTOR_EXTRACT);
    let wants_inversion = wants(&CodeActionKind::REFACTOR_REWRITE);
    if !wants_function && !wants_inversion {
        return Vec::new();
    }

    let text = lines.text();
    let tree = Tree::read(text);
    let code = Code::new(text, &tree);
    let uri = &params.text_document.uri;
    let mut offers = Vec::new();
    if wants_function {
        let action = |title: &str, what: &str, (first, last): (usize, usize)| CodeAction {
            title: title.to_owned(),
            kind: Some(CodeActionKind::REFACTOR_EXTRACT),
            data: Some(json!({
                "extract": what, "uri": uri, "text": stamp(text), "first": first, "last": last,
            })),
            ..CodeAction::default()
        };
        if let Some(steps) = steps_in(&code, start, end) {
            offers.push(action("Make a function of this", "function", steps));
        }
        if let Some(value) = value_at(&code, start, end) {
            offers.push(action("Give this a name", "variable", (value, value)));
        }
    }
    if wants_inversion {
        offers.extend(inversion(uri, &code, lines, start, known));
    }
    offers
}

/// The statements that are selected from `start` to `end`, all of each.
fn steps_in(code: &Code, start: usize, end: usize) -> Option<(usize, usize)> {
    let is_nothing = |text: &str| {
        text.lines().all(|line| {
            let line = line.trim();
            line.is_empty() || line.starts_with("//")
        })
    };
    let mut blocks = (0..code.tree.nodes.len()).filter(|node| code.kind(*node) == NodeKind::Block);
    blocks.find_map(|block| {
        let steps = code.children(block);
        let mut steps = steps.into_iter().filter(|step| {
            let (from, to) = code.place(*step);
            start <= from && to <= end
        });
        let first = steps.next()?;
        let last = steps.last().unwrap_or(first);
        let (from, to) = (code.place(first).0, code.place(last).1);
        let is_all = is_nothing(&code.text[start..from]) && is_nothing(&code.text[to..end]);
        is_all.then_some((first, last))
    })
}

/// The value that is selected from `start` to `end`.
fn value_at(code: &Code, start: usize, end: usize) -> Option<usize> {
    let selected = &code.text[start..end];
    let start = start + selected.len() - selected.trim_start().len();
    let end = start + selected.trim().len();
    let mut nodes = 1..code.tree.nodes.len();
    let node =
        nodes.find(|node| code.place(*node) == (start, end) && is_value(code.kind(*node)))?;
    let is_other = matches!(code.part(node), Part::Name | Part::Target | Part::Callee);
    (!is_other && !code.is_step(node)).then_some(node)
}

/// The `if` whose first line `at` is in, turned around.
fn inversion(
    uri: &Url,
    code: &Code,
    lines: &LineIndex,
    at: usize,
    known: Option<(&Retained, FileId)>,
) -> Option<CodeAction> {
    let nodes = (1..code.tree.nodes.len()).rev();
    let mut ifs = nodes.filter(|node| code.kind(*node) == NodeKind::If);
    let node = ifs.find(|node| {
        let start = code.place(*node).0;
        start <= at && at <= code.line_end(start)
    })?;
    if known.is_some_and(|(retained, file)| asks_for_failure(retained, file, code, node)) {
        return None;
    }
    let change = edited(uri.clone(), code, &[Edit::Invert(node)], None).ok()?;
    Some(CodeAction {
        title: "Turn this `if` around".to_owned(),
        kind: Some(CodeActionKind::REFACTOR_REWRITE),
        edit: Some(workspace_edit(uri, &change, lines)),
        ..CodeAction::default()
    })
}

fn workspace_edit(uri: &Url, change: &FileChange, lines: &LineIndex) -> WorkspaceEdit {
    let edits = change.cuts.iter().map(|cut| {
        let range = Range::new(lines.position(cut.start), lines.position(cut.end));
        TextEdit::new(range, cut.text.clone())
    });
    WorkspaceEdit {
        changes: Some([(uri.clone(), edits.collect())].into()),
        ..WorkspaceEdit::default()
    }
}

/// Works an offer out (`codeAction/resolve`).
pub struct ExtractJob {
    /// The offer as it was sent.
    pub action: Value,
    /// A compile of the texts of now, which keeps what they mean.
    pub check: Job,
}

impl ExtractJob {
    /// The offer with its edit, or why there is none. `None` when nobody wants it any more.
    pub fn run(self, parsed: &mut ParsedFiles) -> Option<Result<Value, String>> {
        let Self { mut action, check } = self;
        let data = action["data"].clone();
        let number = |name: &str| {
            data[name]
                .as_u64()
                .and_then(|row| usize::try_from(row).ok())
        };
        let uri = data["uri"].as_str().and_then(|uri| Url::parse(uri).ok());
        let (Some(uri), Some(first), Some(last)) = (uri, number("first"), number("last")) else {
            return Some(Err("It says nothing to do".to_owned()));
        };
        let document = check.documents.get(&uri);
        let text = document.map(|document| document.text.clone());
        let Some(text) = text.filter(|text| data["text"].as_str() == Some(&stamp(text))) else {
            return Some(Err(super::IS_OLD.to_owned()));
        };
        let what = if data["extract"] == "variable" {
            Extract::Variable
        } else {
            Extract::Function
        };

        let overlay = check.documents.overlay();
        let (cancel, settings) = (check.cancel.clone(), check.settings.clone());
        let (root, path) = (
            check.root.clone(),
            check.documents.path_of(&uri).map(PathBuf::from),
        );
        let compiled = check.run()?;
        let own = compiled.per_file.get(&canonical_file_uri(&uri));
        let retained = own.map(|own| &**own).or(compiled.project.as_ref());
        let (Some(retained), Some(root), Some(path)) = (retained, root, path) else {
            return Some(Err("It is in no project".to_owned()));
        };
        let view = Trees::default().view(&uri, &text, &text, |_| true);
        let file = file_for(retained, &uri);
        let Some(asked) = file.and_then(|file| Asked::new(retained, file, &view, true)) else {
            return Some(Err(NOT_CHECKED.to_owned()));
        };

        let code = Code::new(&text, &view.tree);
        let changes = extraction(
            &asked,
            &uri,
            &code,
            what,
            (first, last),
            &free_name(&code, what),
        );
        let changes = match changes {
            Ok(changes) => changes,
            Err(why) => return Some(Err(why)),
        };
        let diagnostics: &[Diagnostic] = retained.session.diags.diagnostics();
        let ways = changes.iter().enumerate().map(|(row, change)| Way {
            files: vec![change.new_text(path.clone())],
            reply: json!({ "way": row }),
        });
        let accept = AcceptJob {
            overlay,
            root,
            settings,
            cancel,
            ways: ways.collect(),
            read: files_read(&retained.session),
            known: known_of(diagnostics),
            is_question: false,
        };
        let answer = accept.run(parsed)?;
        if let Some(why) = answer["why"].as_str() {
            return Some(Err(why.to_owned()));
        }
        let way = answer["way"]
            .as_u64()
            .and_then(|row| usize::try_from(row).ok());
        let change = &changes[way.unwrap_or(0)];
        action["edit"] = json!(workspace_edit(&uri, change, &LineIndex::new(&text)));
        Some(Ok(action))
    }
}

/// A name that nothing in the file has. Whoever gets it gives it a better one.
fn free_name(code: &Code, what: Extract) -> String {
    let name = match what {
        Extract::Function => "new_function",
        Extract::Variable => "new_value",
    };
    let mut names = (1..).map(|number| {
        if number == 1 {
            name.to_owned()
        } else {
            format!("{name}_{number}")
        }
    });
    let free = names.find(|name| !code.text.contains(name.as_str()));
    free.unwrap_or_default()
}
