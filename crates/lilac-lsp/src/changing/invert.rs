//! What the last check knows of an `if` that is to be turned around.

use lilac_hir::{HirCallee, HirExpr, HirExprKind};
use lilac_span::FileId;
use lilac_tree::{NodeKind, Part};

use super::edits::Edit;
use super::text::Code;
use crate::index::Retained;

/// How the opposite of a comparison is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opposite {
    /// With the opposite sign: `count <= 5` for `count > 5`.
    Sign,
    /// With `not`, for a type that hasn't the other operator.
    Not,
}

/// The opposite of the comparison `sign`, and the hooks of the two. `==` and `!=` need none.
pub(super) fn opposite_of(sign: &str) -> Option<(&'static str, Option<[&'static str; 2]>)> {
    const LESS: &str = "@less_than";
    const GREATER: &str = "@greater_than";
    const AT_MOST: &str = "@less_than_or_equal";
    const AT_LEAST: &str = "@greater_than_or_equal";
    Some(match sign {
        "==" => ("!=", None),
        "!=" => ("==", None),
        "<" => (">=", Some([LESS, AT_LEAST])),
        ">=" => ("<", Some([AT_LEAST, LESS])),
        ">" => ("<=", Some([GREATER, AT_MOST])),
        "<=" => (">", Some([AT_MOST, GREATER])),
        _ => return None,
    })
}

/// Turns the `if` at `node` around, or says why it can't be. `known` is the last check of the file. A text that
/// isn't the one it saw is taken by its words alone.
pub fn inversion(
    known: Option<(&Retained, FileId)>,
    code: &Code,
    node: usize,
) -> Result<Edit, String> {
    let known = known.filter(|(retained, file)| {
        let source = retained.session.source_map.file(*file);
        source.is_some_and(|source| source.src == code.text)
    });
    let Some(((retained, file), condition)) = known.zip(code.child(node, Part::Condition)) else {
        return Ok(Edit::Invert(node, Opposite::Sign));
    };
    if can_fail(retained, file, code, condition) {
        return Err(
            "It asks whether a call works, and there is no way to ask whether it fails".to_owned(),
        );
    }
    let opposite = if lacks_opposite(retained, file, code, condition) {
        Opposite::Not
    } else {
        Opposite::Sign
    };
    Ok(Edit::Invert(node, opposite))
}

/// Whether `condition` is a call that can fail. With `not` before it, that would be no code, and only its
/// declaration says so.
fn can_fail(retained: &Retained, file: FileId, code: &Code, condition: usize) -> bool {
    if code.kind(condition) != NodeKind::Call {
        return false;
    }
    let (Some(callee), Some(analysis)) = (
        code.child(condition, Part::Callee),
        retained.session.analysis(),
    ) else {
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

/// Whether `condition` compares values of a type that hasn't the opposite operator.
fn lacks_opposite(retained: &Retained, file: FileId, code: &Code, condition: usize) -> bool {
    let condition = code.unwrapped(condition);
    let Some((_, sign, _)) = code.comparison(condition) else {
        return false;
    };
    let (Some((_, Some([own, other]))), Some(analysis)) =
        (opposite_of(sign.trim()), retained.session.analysis())
    else {
        return false;
    };
    let resolved = &analysis.resolved;
    let has_other = |callee: &HirCallee| match callee {
        HirCallee::Func(key) if resolved.def(key.def).name == own => {
            let params = |def| Some(&analysis.sigs.get(def)?.params);
            let wanted = params(&key.def);
            let mut others = resolved.hooks.iter();
            Some(others.any(|hook| resolved.def(*hook).name == other && params(hook) == wanted))
        }
        // What a test says of a parameter's type is only this operator.
        HirCallee::Assumed { name, .. } if name == own => Some(false),
        _ => None,
    };

    let (start, end) = code.place(condition);
    let mut lacks = false;
    let funcs = analysis.hir.funcs.iter().chain(&analysis.templates);
    for body in funcs.filter_map(|func| func.body.as_ref()) {
        body.walk_exprs(&mut |expr: &HirExpr| {
            let span = expr.span;
            if span.file == file && (span.lo.0 as usize, span.hi.0 as usize) == (start, end) {
                if let HirExprKind::Call { callee, .. } = &expr.kind {
                    lacks |= has_other(callee) == Some(false);
                }
            }
        });
    }
    lacks
}
