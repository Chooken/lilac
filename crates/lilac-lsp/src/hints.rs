//! Faded hints: unused names, unreachable statements and statements whose
//! value has no effect. They are computed here from a retained analysis and
//! published beside the compiler's diagnostics as `Hint` + `Unnecessary`;
//! the compiler never reports them, so the command line prints nothing for
//! them. Discarded call results are never flagged.
//!
//! They are keyed by span, not by `ExprId`: a hint is about source text,
//! which every instance of a generic shares, each with numbers of its own.

use lilac_ast::{Param, TypeShape};
use lilac_error::Level;
use lilac_hir::LocalKind;
use lilac_resolve::{DefKind, Visibility};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;
use lsp_types::{Diagnostic as LspDiagnostic, DiagnosticSeverity, DiagnosticTag, TextEdit};

use crate::convert::span_range;
use crate::docs;
use crate::index::Retained;

/// One faded hint: where, and what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    /// The faded range: a name, or the unreachable statements.
    pub span: Span,
    /// The hover text.
    pub message: String,
    /// What to write in its place, offered as a quick fix.
    pub replacement: Option<&'static str>,
}

/// Every hint of `retained`'s compile, in source order.
///
/// Names and statements inside a scope with an error get none: what the
/// checker skipped after the error may be what uses them.
#[must_use]
pub fn hints(retained: &Retained) -> Vec<Hint> {
    let Some(analysis) = retained.session.analysis() else {
        return Vec::new();
    };
    let sources = &retained.session.source_map;
    let index = &retained.index;
    let errors: Vec<Span> = retained
        .session
        .diags
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.level == Level::Error)
        .flat_map(|diagnostic| diagnostic.labels.iter().map(|label| label.span))
        .collect();
    let has_error = |scope: Span| errors.iter().any(|error| contains(scope, *error));
    let text = |span: Span| sources.span_text(span).unwrap_or_default().to_owned();
    let mut unreachable = analysis.hir.unreachable.clone();
    unreachable.sort_by_key(|span| (span.file.0, span.lo.0, span.hi.0));
    unreachable.dedup();
    let mut hints = Vec::new();

    // Locals and parameters: a declaration that is its own only site
    // (unreachable code is faded whole instead).
    let mut used: HashSet<Span> = HashSet::default();
    for site in &index.locals {
        if site.span != site.decl {
            used.insert(site.decl);
        }
    }
    for site in &index.locals {
        let name = text(site.decl);
        if site.span != site.decl
            || used.contains(&site.decl)
            || site.kind == LocalKind::Signature
            || name == "self"
            || name.starts_with('_')
            || has_error(site.scope)
            || unreachable.iter().any(|span| contains(*span, site.decl))
        {
            continue;
        }
        let what = if site.kind == LocalKind::Param {
            "parameter"
        } else {
            "local"
        };
        hints.push(Hint {
            span: site.decl,
            message: format!("{what} `{name}` is never used"),
            replacement: None,
        });
    }

    // `using … as` aliases: a declaration no path head names.
    let mut named: HashMap<Span, bool> = HashMap::default();
    for site in &index.aliases {
        *named.entry(site.decl).or_default() |= site.span != site.decl;
    }
    for (decl, is_used) in named {
        if !is_used {
            hints.push(Hint {
                span: decl,
                message: format!("alias `{}` is never used", text(decl)),
                replacement: None,
            });
        }
    }

    unused_private_items(retained, &mut hints);
    unresolved_doc_links(retained, &mut hints);
    old_reference_words(retained, &mut hints);
    needless_breaks(retained, &mut hints);
    repeated_types(retained, &mut hints);

    // The rest of a block after `return`, `break`, `continue`, `@panic` or
    // `@trap`.
    for &span in &unreachable {
        if !has_error(span) {
            hints.push(Hint {
                span,
                message: "unreachable code".to_owned(),
                replacement: None,
            });
        }
    }

    // Statements whose value has no effect (`5 + 5`). Every instance of a
    // generic records its body, so a span can repeat.
    let mut no_effect = analysis.hir.no_effect.clone();
    no_effect.sort_by_key(|span| (span.file.0, span.lo.0, span.hi.0));
    no_effect.dedup();
    for span in no_effect {
        if !has_error(span) && !unreachable.iter().any(|outer| contains(*outer, span)) {
            hints.push(Hint {
                span,
                message: "this value is never used".to_owned(),
                replacement: None,
            });
        }
    }

    hints.sort_by_key(|hint| (hint.span.file.0, hint.span.lo.0, hint.span.hi.0));
    hints
}

/// Top-level `private` items nothing names.
fn unused_private_items(retained: &Retained, hints: &mut Vec<Hint>) {
    let Some(analysis) = retained.session.analysis() else {
        return;
    };
    let used: HashSet<_> = retained.index.uses.iter().map(|site| site.def).collect();
    for id in analysis.resolved.ids() {
        let def = analysis.resolved.def(id);
        let item = matches!(
            def.kind,
            DefKind::Func(_)
                | DefKind::Object { .. }
                | DefKind::Enum { .. }
                | DefKind::Alias(_)
                | DefKind::Const { .. }
                | DefKind::Global { .. }
        );
        if item
            && def.parent.is_none()
            && def.vis == Visibility::Private
            && !def.name_span.is_dummy()
            && !used.contains(&id)
            // `lilac test` runs a test; nothing names it.
            && analysis.resolved.test_index(id).is_none()
        {
            hints.push(Hint {
                span: def.name_span,
                message: format!("`{}` is never used", def.name),
                replacement: None,
            });
        }
    }
}

/// `lent T` in a function's slots: the old name for `ref T`, which still
/// means the same.
fn old_reference_words(retained: &Retained, hints: &mut Vec<Hint>) {
    let Some(analysis) = retained.session.analysis() else {
        return;
    };
    let mut slots: Vec<&Param> = Vec::new();
    for id in analysis.resolved.ids() {
        if let Some(func) = analysis.resolved.def(id).func() {
            slots.extend(&func.params);
            slots.extend(&func.returns);
        }
    }
    while let Some(slot) = slots.pop() {
        if let TypeShape::Function(func) = &slot.ty.shape {
            slots.extend(&func.params);
            slots.extend(&func.returns);
        }
        let at = slot.ty.span;
        if slot.ty.is_lent && !at.is_dummy() {
            hints.push(Hint {
                span: Span::new(at.lo.0, at.lo.0 + 4, at.file),
                message: "`lent` is the old name for `ref`: a `ref` parameter lends for the call"
                    .to_owned(),
                replacement: Some("ref"),
            });
        }
    }
}

/// An `else break` after a `loop if`, which ends by itself. One with a
/// comment is left alone: the fix would delete it.
fn needless_breaks(retained: &Retained, hints: &mut Vec<Hint>) {
    let Some(analysis) = retained.session.analysis() else {
        return;
    };
    // A generic's body is checked once per instance.
    let spans: HashSet<Span> = analysis.hir.needless_breaks.iter().copied().collect();
    let sources = &retained.session.source_map;

    for span in spans {
        let text = sources.span_text(span).unwrap_or_default();
        if text.contains("//") {
            continue;
        }

        hints.push(Hint {
            span,
            message: "`loop if` ends when its condition is false, so this is not needed".to_owned(),
            replacement: Some(""),
        });
    }
}

/// A type that a declaration says twice: `x: List[Int] = List[Int].new()` may be
/// `x: List[Int].new()`, and `x: Point = Point { … }` may be `x: Point { … }`.
fn repeated_types(retained: &Retained, hints: &mut Vec<Hint>) {
    let Some(analysis) = retained.session.analysis() else {
        return;
    };
    // A generic's body is checked once per instance.
    let sites: HashSet<(Span, Span)> = analysis.hir.repeated_types.iter().copied().collect();
    let sources = &retained.session.source_map;
    let text = |span: Span| sources.span_text(span).unwrap_or_default();

    for (ty, value) in sites {
        let between = Span::new(ty.hi.0, value.lo.0, ty.file);
        if text(between).trim() != "=" {
            continue;
        }

        // `.new()` alone says no type, and another name for it is no repeat.
        let said = if text(value).starts_with('.') {
            0
        } else if follows_type(text(value), text(ty)) {
            ty.hi.0 - ty.lo.0
        } else {
            continue;
        };
        hints.push(Hint {
            span: Span::new(ty.hi.0, value.lo.0 + said, ty.file),
            message: "the type is already said, so this is not needed".to_owned(),
            replacement: Some(""),
        });
    }
}

/// Whether `value` is `ty`, then a function of it or a literal's fields.
fn follows_type(value: &str, ty: &str) -> bool {
    let rest = value.strip_prefix(ty).map(str::trim_start);
    rest.is_some_and(|rest| rest.starts_with(['.', '{']))
}

/// Doc links (`[List.add]`) that name nothing: left as written in the
/// hover, faded here. A link to a namespace names something.
fn unresolved_doc_links(retained: &Retained, hints: &mut Vec<Hint>) {
    let Some(analysis) = retained.session.analysis() else {
        return;
    };
    let resolved = &analysis.resolved;
    for id in resolved.ids() {
        let Some(doc) = resolved.def(id).doc.as_ref() else {
            continue;
        };
        let Some(source) = retained.session.source_map.file(doc.span.file) else {
            continue;
        };
        for link in docs::links(&doc.text) {
            if resolved.doc_link(id, &link.path).is_some() {
                continue;
            }
            if let Some(span) = docs::link_span(&source.src, doc, &link) {
                hints.push(Hint {
                    span,
                    message: format!("`{}` names nothing", link.path),
                    replacement: None,
                });
            }
        }
    }
}

/// `hint` as a faded LSP diagnostic, or `None` when its file is unknown.
#[must_use]
pub fn to_lsp_hint(retained: &Retained, hint: &Hint) -> Option<LspDiagnostic> {
    let range = span_range(&retained.session.source_map, hint.span)?;
    // What `textDocument/codeAction` reads (`convert::fixes`).
    let data = hint.replacement.and_then(|text| {
        let uri = retained.file_uris.get(&hint.span.file)?;
        let edit = TextEdit::new(range, text.to_owned());
        Some(serde_json::json!({ "fixes": [{ "uri": uri, "edit": edit }] }))
    });
    Some(LspDiagnostic {
        range,
        data,
        severity: Some(DiagnosticSeverity::HINT),
        source: Some("lilac".to_owned()),
        message: hint.message.clone(),
        tags: Some(vec![DiagnosticTag::UNNECESSARY]),
        ..LspDiagnostic::default()
    })
}

/// Whether `outer` covers `inner` (same file).
fn contains(outer: Span, inner: Span) -> bool {
    outer.file == inner.file && outer.lo.0 <= inner.lo.0 && inner.hi.0 <= outer.hi.0
}
