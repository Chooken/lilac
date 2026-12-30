//! What the last check knows of an `if` that is to be turned around.

use lilac_driver::Analysis;
use lilac_hir::HirCallee;
use lilac_resolve::{DefId, Resolved};
use lilac_span::hash::HashMap;
use lilac_span::{FileId, Span};
use lilac_tree::{NodeKind, Part};
use lilac_ty::FuncSig;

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
    if !matches!(opposite_of(sign.trim()), Some((_, Some(_)))) {
        return false;
    }
    let (start, end) = code.place(condition);
    let place = (file.0, start, end);
    let of = |span: &Span| (span.file.0, span.lo.0 as usize, span.hi.0 as usize);
    let found = retained
        .index
        .without_opposite
        .binary_search_by_key(&place, of);
    found.is_ok()
}

/// Which comparisons have an opposite, found once for each.
pub struct Opposites<'a> {
    resolved: &'a Resolved,
    sigs: &'a HashMap<DefId, FuncSig>,
    lack: HashMap<DefId, bool>,
}

impl<'a> Opposites<'a> {
    pub fn new(analysis: &'a Analysis) -> Self {
        Self {
            resolved: &analysis.resolved,
            sigs: &analysis.sigs,
            lack: HashMap::default(),
        }
    }

    /// Whether `callee` compares, and its type hasn't the opposite operator.
    pub fn lacks_one(&mut self, callee: &HirCallee) -> bool {
        let opposite = |name: &str| {
            let hooks = ["<", ">=", ">", "<="]
                .iter()
                .filter_map(|sign| opposite_of(sign)?.1);
            hooks
                .into_iter()
                .find_map(|[own, other]| (own == name).then_some(other))
        };
        match callee {
            HirCallee::Func(key) => {
                let (resolved, sigs) = (self.resolved, self.sigs);
                *self.lack.entry(key.def).or_insert_with(|| {
                    let Some(other) = opposite(&resolved.def(key.def).name) else {
                        return false;
                    };
                    let params = |def| Some(&sigs.get(def)?.params);
                    let wanted = params(&key.def);
                    let mut others = resolved.hooks.iter();
                    !others.any(|hook| resolved.def(*hook).name == other && params(hook) == wanted)
                })
            }
            // What a test says of a parameter's type is only this operator.
            HirCallee::Assumed { name, .. } => opposite(name).is_some(),
            _ => false,
        }
    }
}
