//! `textDocument/codeAction`: quick fixes over the fixes a published
//! diagnostic carries in its `data` (`convert::fixes`), so no compile is
//! consulted, "add the missing arms" over the last compile's `match`
//! statements, and "fix all" over its sure fixes.

use std::fmt::Write as _;

use lilac_error::edits;
use lilac_hir::MatchSite;
use lilac_span::{BytePos, FileId};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, CodeActionParams, Range, TextEdit, Url,
    WorkspaceEdit,
};

use crate::changing::layout_cuts;
use crate::convert::LineIndex;
use crate::handlers::file_for;
use crate::index::Retained;

/// The kind of [`fix_all`], under the protocol's `source.fixAll`.
pub const FIX_ALL: &str = "source.fixAll.lilac";

/// Whether the request takes actions of `kind`.
fn wants(params: &CodeActionParams, kind: &CodeActionKind) -> bool {
    let only = params.context.only.as_ref();
    only.is_none_or(|only| {
        only.iter()
            .any(|only| kind.as_str().starts_with(only.as_str()))
    })
}

/// "Add the missing arms" for the `match` statement that starts on the
/// request's line, has no `else` and leaves variants out: an empty arm for
/// each, before its closing `}`. `retained` is a compile of `lines`' text.
#[must_use]
pub fn missing_arms(
    params: &CodeActionParams,
    retained: &Retained,
    lines: &LineIndex,
) -> Option<CodeActionOrCommand> {
    if !wants(params, &CodeActionKind::REFACTOR_REWRITE) {
        return None;
    }
    let uri = &params.text_document.uri;
    let file = file_for(retained, uri)?;
    let line = params.range.start.line;
    let on_line = |site: &&MatchSite| {
        site.span.file == file && lines.position(site.span.lo.0 as usize).line == line
    };
    let sites = retained
        .session
        .output
        .analysis
        .as_ref()?
        .hir
        .matches
        .iter();
    let site = sites.filter(on_line).max_by_key(|site| site.span.lo)?;
    let text = lines.text();
    let close = (site.span.hi.0 as usize).checked_sub(1)?;
    let line_start = |at: usize| text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let start = line_start(site.span.lo.0 as usize);
    let indent: String = text[start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let mut arms = String::new();
    for name in &site.missing {
        let _ = write!(arms, "{indent}    .{name} {{\n{indent}    }}\n");
    }
    // The arms go on the lines before the `}`, which gets one of its own.
    let close_line = line_start(close);
    let (at, new_text) = if text[close_line..close].trim().is_empty() {
        (close_line, arms)
    } else {
        (close, format!("\n{arms}{indent}"))
    };
    let position = lines.position(at);
    let edit = TextEdit::new(Range::new(position, position), new_text);
    Some(CodeActionOrCommand::CodeAction(CodeAction {
        title: "Add the missing arms".to_owned(),
        kind: Some(CodeActionKind::REFACTOR_REWRITE),
        edit: Some(WorkspaceEdit {
            changes: Some([(uri.clone(), vec![edit])].into()),
            ..WorkspaceEdit::default()
        }),
        ..CodeAction::default()
    }))
}

/// "Fix all": every sure fix in the document at once, as one round of
/// `lilac fix` makes them. Only for a request that asks for it by name, such as an
/// editor's "Fix All" or its actions on save. `retained` is a compile of `lines`'
/// text.
#[must_use]
pub fn fix_all(
    params: &CodeActionParams,
    retained: &Retained,
    lines: &LineIndex,
) -> Option<CodeActionOrCommand> {
    params.context.only.as_ref()?;
    let kind = CodeActionKind::from(FIX_ALL);
    if !wants(params, &kind) {
        return None;
    }
    let uri = &params.text_document.uri;
    let file = file_for(retained, uri)?;
    let mut fixes = retained.session.sure_fixes();
    fixes.retain(|fix| fix.suggestion.span.file == file);

    let chosen = edits::together(lines.text(), fixes.iter().map(|fix| &fix.suggestion));
    if chosen.is_empty() {
        return None;
    }
    let position = |at: BytePos| lines.position(at.0 as usize);
    let chosen = chosen.into_iter().map(|edit| {
        let range = Range::new(position(edit.span.lo), position(edit.span.hi));
        TextEdit::new(range, edit.text)
    });
    Some(CodeActionOrCommand::CodeAction(CodeAction {
        title: "Fix everything the compiler is sure of".to_owned(),
        kind: Some(kind),
        edit: Some(WorkspaceEdit {
            changes: Some([(uri.clone(), chosen.collect())].into()),
            ..WorkspaceEdit::default()
        }),
        ..CodeAction::default()
    }))
}

/// The edits that lay a document out as `lilac fmt` does ([`layout_cuts`]). `None` for one that doesn't parse, whose errors are shown
/// already, or that a program wrote.
#[must_use]
pub fn format(lines: &LineIndex) -> Option<Vec<TextEdit>> {
    let text = lines.text();
    if lilac_format::is_generated(text) {
        return None;
    }
    let laid_out = lilac_format::format(text, FileId(0)).ok()?;
    let edits = layout_cuts(text, &laid_out).into_iter().map(|cut| {
        let range = Range::new(lines.position(cut.start), lines.position(cut.end));
        TextEdit::new(range, cut.text)
    });
    Some(edits.collect())
}

/// What the fix `edit` is called.
pub(crate) fn fix_title(edit: &TextEdit) -> String {
    let new = edit.new_text.trim();
    if new.is_empty() {
        return "Remove this".to_owned();
    }
    let verb = if edit.range.start == edit.range.end {
        "Add"
    } else {
        "Change to"
    };
    format!("{verb} `{new}`")
}

/// One quick fix per fix of each diagnostic in the request's context.
#[must_use]
pub fn code_actions(params: &CodeActionParams) -> Vec<CodeActionOrCommand> {
    if !wants(params, &CodeActionKind::QUICKFIX) {
        return Vec::new();
    }
    let mut actions = Vec::new();
    for diagnostic in &params.context.diagnostics {
        let Some(fixes) = diagnostic
            .data
            .as_ref()
            .and_then(|data| data.get("fixes"))
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        for fix in fixes {
            let Some(uri) = fix
                .get("uri")
                .and_then(serde_json::Value::as_str)
                .and_then(|uri| Url::parse(uri).ok())
            else {
                continue;
            };
            let Some(edit) = fix
                .get("edit")
                .and_then(|edit| serde_json::from_value::<TextEdit>(edit.clone()).ok())
            else {
                continue;
            };
            // The fix is for the document the diagnostic was published on.
            let uri = if crate::roots::canonical_file_uri(&uri)
                == crate::roots::canonical_file_uri(&params.text_document.uri)
            {
                params.text_document.uri.clone()
            } else {
                uri
            };
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: fix_title(&edit),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![diagnostic.clone()]),
                edit: Some(WorkspaceEdit {
                    changes: Some([(uri, vec![edit])].into()),
                    ..WorkspaceEdit::default()
                }),
                is_preferred: Some(fixes.len() == 1),
                ..CodeAction::default()
            }));
        }
    }
    actions
}
