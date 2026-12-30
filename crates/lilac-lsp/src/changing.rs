//! `lilac/change`, `lilac/rename`, `lilac/extract` and `lilac/accepts`: changes of a file by its tree, for programs
//! that show code as something else than text (`docs/code-api-plan.md`, "Changing").
//!
//! An edit is made of places in the text, so what nobody asked to change is never written again
//! (`changing/edits.rs`). The parser then reads the result, and it has to be the old tree but for
//! what was asked for (`changing/text.rs`). Nothing here changes a file: the reply says what would be where.

mod accepting;
mod edits;
mod extract;
mod layout;
mod offers;
mod rename;
#[cfg(test)]
mod tests;
mod text;
mod usings;

use std::path::PathBuf;

use lilac_resolve::Resolved;
use lilac_span::{FileId, Span};
use lilac_tree::{NodeKind, Part, Tree};
use lsp_types::Url;
use serde_json::{json, Value};

pub use accepting::{files_read, known_of, AcceptJob, Known, NewText, Way};
pub use edits::{Edit, Place};
pub use offers::{offers, ExtractJob};
pub use rename::{renamable, rename, Renamed};
pub use text::{Changed, Code, Cut};

use crate::index::Retained;
use crate::meaning::Asked;
use crate::navigate;

/// What an answer says when the last check is older than the code.
pub const NOT_CURRENT: &str = "The project isn't checked with the last change yet";

/// What an answer says to a change of another text than there is.
pub const IS_OLD: &str = "The code has changed since, so this change doesn't fit any more";

/// One file with a change: the places, and all of it afterwards.
pub struct FileChange {
    pub uri: Url,
    pub before: String,
    pub cuts: Vec<Cut>,
    pub changed: Changed,
}

/// The change of one file with `edits`. `known` is what the last check knew of it.
pub fn edited(
    uri: Url,
    code: &Code,
    edits: &[Edit],
    known: Option<(&Resolved, FileId)>,
) -> Result<FileChange, String> {
    changed(uri, code, edits::cuts_of(code, edits)?, known)
}

fn changed(
    uri: Url,
    code: &Code,
    cuts: Vec<Cut>,
    known: Option<(&Resolved, FileId)>,
) -> Result<FileChange, String> {
    let (mut cuts, changed) = usings::with_usings(code, cuts, known)?;
    cuts.sort_by_key(|cut| (cut.start, cut.end));
    // One that puts back what was there is none.
    cuts.retain(|cut| code.text[cut.start..cut.end] != cut.text);
    Ok(FileChange {
        uri,
        before: code.text.to_owned(),
        cuts,
        changed,
    })
}

/// Whether the `if` at `node` asks a call that can fail, as far as the check `retained` knows. With `not` before
/// it, that would be no code, and only its declaration says so.
#[must_use]
pub fn asks_for_failure(retained: &Retained, file: FileId, code: &Code, node: usize) -> bool {
    let source = retained.session.source_map.file(file);
    if source.is_none_or(|source| source.src != code.text) {
        return false;
    }
    let call = code.child(node, Part::Condition);
    let call = call.filter(|call| code.kind(*call) == NodeKind::Call);
    let Some(callee) = call.and_then(|call| code.child(call, Part::Callee)) else {
        return false;
    };
    let Some(analysis) = retained.session.analysis() else {
        return false;
    };
    let (start, end) = code.place(callee);
    let uses = retained.index.uses.iter().filter(|site| {
        site.span.file == file && start <= site.span.lo.0 as usize && site.span.hi.0 as usize <= end
    });
    let functions = uses.filter_map(|site| {
        let function = analysis.resolved.def(site.def).func()?;
        Some((site.span.lo.0, function.failures.is_some()))
    });
    functions.max().is_some_and(|(_, fails)| fails)
}

/// Why such an `if` can't be turned around.
pub const ASKS_FOR_FAILURE: &str =
    "It asks whether a call works, and there is no way to ask whether it fails";

/// What tells one text from another: FNV-1a, 64 bits, which `libraries/Lilac` works out too.
#[must_use]
pub fn stamp(text: &str) -> String {
    let mut sum: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        sum = (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    }
    sum.to_string()
}

impl FileChange {
    /// It as a reply has it.
    #[must_use]
    pub fn written(&self) -> Value {
        let cuts = self.cuts.iter().map(|cut| {
            json!({
                "start": cut.start,
                "end": cut.end,
                "old": &self.before[cut.start..cut.end],
                "new": cut.text,
            })
        });
        json!({
            "uri": self.uri,
            "before": stamp(&self.before),
            "after": stamp(&self.changed.text),
            "edits": cuts.collect::<Vec<_>>(),
        })
    }

    /// The texts for a check of it.
    #[must_use]
    pub fn new_text(&self, path: PathBuf) -> NewText {
        NewText {
            path,
            before: self.before.clone(),
            after: self.changed.text.clone(),
        }
    }
}

/// The change of the file `text` where each of `spans` becomes `new`.
pub fn renamed_file(uri: Url, text: &str, spans: &[Span], new: &str) -> Result<FileChange, String> {
    let tree = Tree::read(text);
    let code = Code::new(text, &tree);
    let cuts = spans
        .iter()
        .map(|span| Cut::new(span.lo.0 as usize, span.hi.0 as usize, new));
    changed(uri, &code, cuts.collect(), None)
}

/// `text` with the change `file` of a reply. `None` when it was made for another text.
#[must_use]
pub fn put_back(text: &str, file: &Value) -> Option<String> {
    if file["before"].as_str() != Some(&stamp(text)) {
        return None;
    }
    let mut changed = String::with_capacity(text.len());
    let mut copied = 0;
    for edit in file["edits"].as_array()? {
        let place = |name: &str| usize::try_from(edit[name].as_u64()?).ok();
        changed.push_str(text.get(copied..place("start")?)?);
        changed.push_str(edit["new"].as_str()?);
        copied = place("end")?;
    }
    changed.push_str(text.get(copied..)?);
    Some(changed)
}

/// What a request for [`extraction`] asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Extract {
    /// A function of some statements.
    Function,
    /// A variable of a value.
    Variable,
}

/// The ways to make a function or a variable called `name` of what is from `first` to `last`.
pub fn extraction(
    asked: &Asked,
    uri: &Url,
    code: &Code,
    what: Extract,
    nodes: (usize, usize),
    name: &str,
) -> Result<Vec<FileChange>, String> {
    let ways = match what {
        Extract::Function => extract::function(asked, code, nodes.0, nodes.1, name)?,
        Extract::Variable => extract::variable(asked, code, nodes.0, name)?,
    };
    let known = Some((&asked.analysis.resolved, asked.file));
    let mut changes = Vec::new();
    let mut why = String::new();
    for cuts in ways {
        match changed(uri.clone(), code, cuts, known) {
            Ok(change) => changes.push(change),
            Err(reason) => why = reason,
        }
    }
    if changes.is_empty() {
        return Err(why);
    }
    Ok(changes)
}

/// What the name `node` stands for, for a rename.
#[must_use]
pub fn target_of(asked: &Asked, node: usize) -> Option<navigate::Target> {
    use crate::meaning::Target;
    match asked.target(node)? {
        Target::Item(def) => Some(navigate::Target::Item(def)),
        Target::Local(decl) => Some(navigate::Target::Local(decl)),
        Target::Builtin(_) => None,
    }
}
